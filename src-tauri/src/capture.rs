use base64::Engine as _;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::clipboard;
use crate::state::{AppState, CaptureSession, OverlaySlot};

pub const CAPTURE_PREFIX: &str = "capture-";

/// 单个显示器的桌面物理矩形（用于前端跨屏坐标映射与同步）。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorRect {
    pub monitor: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
}

/// 新会话通知的载荷。遮罩页收到后立即拉取原始像素并在隐藏态绘好冻结帧，再统一显示。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStart {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub monitors: Vec<MonitorRect>,
    pub windows: Vec<Rect>,
}

/// 多屏同步选区广播载荷：坐标为桌面物理像素，owner 为当前主动操作选区的显示器。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSelectionSync {
    pub seq: u64,
    pub owner: String,
    pub rect: Option<Rect>,
    pub dragging: bool,
    #[serde(default)]
    pub strokes: Option<serde_json::Value>,
}

/// 清空遮罩内存的通知载荷：在遮罩隐藏后释放大图与画布内存。
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureClear {
    pub seq: u64,
}

/// 所有屏幕均完成 GPU 提交后的同帧揭示通知。
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureReveal {
    pub seq: u64,
}

/// 抓屏序号，每次会话自增。
static CAPTURE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn profile_time() -> Option<u128> {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("SNAP_PIN_PROFILE").is_some());
    if !*ENABLED {
        return None;
    }
    Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_micros(),
    )
}

fn profile_at(time: Option<u128>, seq: u64, stage: &'static str, monitor: Option<usize>) {
    use std::io::Write;
    if let Some(us) = time {
        let mut out = std::io::stderr().lock();
        let _ = write!(
            out,
            "SNAP_PIN_PROFILE ts_ms={}.{:03} seq={seq} stage={stage}",
            us / 1000,
            us % 1000
        );
        if let Some(index) = monitor {
            let _ = write!(out, " monitor={index}");
        }
        let _ = writeln!(out);
    }
}

fn profile(seq: u64, stage: &'static str, monitor: Option<usize>) {
    profile_at(profile_time(), seq, stage, monitor);
}

fn next_capture_seq() -> u64 {
    CAPTURE_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

/// 判断给定抓屏序号是否仍是当前最新且活跃的会话。
fn is_seq_active(app: &AppHandle, seq: u64) -> bool {
    if CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst) != seq {
        return false;
    }
    app.try_state::<AppState>()
        .and_then(|state| {
            state
                .captures
                .lock()
                .ok()
                .map(|captures| captures.values().any(|session| session.seq == seq))
        })
        .unwrap_or(false)
}

/// 校验保存路径为 `.png` 后缀，防止写入任意扩展名文件。
pub(crate) fn validate_png_path(path: &str) -> Result<(), String> {
    if std::path::Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        Ok(())
    } else {
        Err("仅支持保存为 .png 文件".to_string())
    }
}

/// 藏起遮罩后等这么久再抓屏，让合成器真正把窗口撤下来。
const HIDE_SETTLE_MS: u64 = 120;

/// 选区矩形：物理像素坐标。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// PNG 编码：固定用「快速压缩 + Sub 过滤」。
///
/// 默认的 Balanced/Adaptive 在整屏图（4K 一张约 3300 万像素）上会多花几倍 CPU，
/// 而这里的图只经过一次进程内 IPC，体积差几十 KB 远不如编码耗时可贵。
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    encode_png_raw(img.as_raw(), img.width(), img.height())
}

/// 直接从 RGBA 缓冲编码 PNG（避免为了编码再造一个 `RgbaImage`）。
pub fn encode_png_raw(raw: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut buf: Vec<u8> = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut buf,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    )
    .write_image(raw, width, height, ExtendedColorType::Rgba8)
    .map_err(|e| format!("PNG 编码失败：{e}"))?;
    Ok(buf)
}

pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    Ok(image::load_from_memory(bytes)
        .map_err(|e| format!("PNG 解码失败：{e}"))?
        .to_rgba8())
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// 解码 base64（容忍 data URL 前缀）。
pub fn decode_b64(text: &str) -> Result<Vec<u8>, String> {
    let raw = match text.find(",") {
        Some(pos) if text[..pos].starts_with("data:") => &text[pos + 1..],
        _ => text,
    };
    base64::engine::general_purpose::STANDARD
        .decode(raw.trim())
        .map_err(|e| format!("base64 解码失败：{e}"))
}

pub(crate) struct MonitorMeta {
    index: usize,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    scale: f32,
}

/// 把键盘焦点交给光标所在的那块遮罩：Esc / Enter 等按键要落在用户正看的屏幕上。
fn focus_overlay_at_cursor(app: &AppHandle) {
    let Ok(cursor) = app.cursor_position() else {
        return;
    };
    let (cursor_x, cursor_y) = (cursor.x as i32, cursor.y as i32);
    for label in overlay_labels(app) {
        let Some(window) = app.get_webview_window(&label) else {
            continue;
        };
        if !matches!(window.is_visible(), Ok(true)) {
            continue;
        }
        let (Ok(position), Ok(size)) = (window.outer_position(), window.outer_size()) else {
            continue;
        };
        let (right, bottom) = (
            position.x + size.width as i32,
            position.y + size.height as i32,
        );
        let inside = cursor_x >= position.x
            && cursor_x < right
            && cursor_y >= position.y
            && cursor_y < bottom;
        if inside {
            let _ = window.set_focus();
            return;
        }
    }
}

/// 开始区域截图：立即返回，抓屏、派发与显示全在后台线程完成。
///
/// 同步命令/热键回调都跑在主线程上，而 xcap 抓屏在锁屏等异常状态下可能长时间阻塞，
/// 因此这里必须把工作挪到独立线程，避免整个应用卡死。
pub fn start_capture(app: &AppHandle) -> Result<(), String> {
    let entry = profile_time();
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = push_capture(&handle, entry) {
            eprintln!("开始截图失败：{err}");
        }
    });
    Ok(())
}

/// 等待上一轮遮罩窗口真正销毁。
///
/// `destroy()` 只是投递事件，webview 的注销是异步的；立刻用同名 label 建窗会报
/// “a webview with label `capture-N` already exists”。
fn wait_overlays_closed(app: &AppHandle, timeout_ms: u64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < deadline {
        let pending = app
            .webview_windows()
            .keys()
            .any(|label| label.starts_with(CAPTURE_PREFIX));
        if !pending {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn monitor_metas(monitors: &[xcap::Monitor]) -> Result<Vec<MonitorMeta>, String> {
    if monitors.is_empty() {
        return Err("未找到可用的显示器".to_string());
    }
    let mut metas = Vec::with_capacity(monitors.len());
    for (index, monitor) in monitors.iter().enumerate() {
        metas.push(MonitorMeta {
            index,
            x: monitor
                .x()
                .map_err(|e| format!("读取显示器坐标失败：{e}"))?,
            y: monitor
                .y()
                .map_err(|e| format!("读取显示器坐标失败：{e}"))?,
            w: monitor
                .width()
                .map_err(|e| format!("读取显示器尺寸失败：{e}"))?,
            h: monitor
                .height()
                .map_err(|e| format!("读取显示器尺寸失败：{e}"))?,
            scale: monitor.scale_factor().unwrap_or(1.0),
        });
    }
    Ok(metas)
}

/// 将单个窗口物理矩形裁剪到虚拟桌面范围内，丢弃过小窗口。
pub(crate) fn clip_window_to_desktop(raw: Rect, desktop: Rect) -> Option<Rect> {
    let left = raw.x.max(desktop.x);
    let top = raw.y.max(desktop.y);
    let right = raw
        .x
        .saturating_add(raw.w)
        .min(desktop.x.saturating_add(desktop.w));
    let bottom = raw
        .y
        .saturating_add(raw.h)
        .min(desktop.y.saturating_add(desktop.h));
    let w = right - left;
    let h = bottom - top;
    if w < 20 || h < 20 {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        w,
        h,
    })
}

fn desktop_bounding_rect(metas: &[MonitorMeta]) -> Rect {
    let mut min_x = i64::MAX;
    let mut min_y = i64::MAX;
    let mut max_x = i64::MIN;
    let mut max_y = i64::MIN;
    for meta in metas {
        let mx = i64::from(meta.x);
        let my = i64::from(meta.y);
        min_x = min_x.min(mx);
        min_y = min_y.min(my);
        max_x = max_x.max(mx.saturating_add(i64::from(meta.w)));
        max_y = max_y.max(my.saturating_add(i64::from(meta.h)));
    }
    if min_x >= max_x || min_y >= max_y {
        return Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }
    Rect {
        x: min_x,
        y: min_y,
        w: max_x - min_x,
        h: max_y - min_y,
    }
}

#[cfg(windows)]
mod win_windows {
    use core::ffi::c_void;

    use super::{Rect, clip_window_to_desktop};

    type HWND = *mut c_void;
    type BOOL = i32;
    type LPARAM = isize;
    type DWORD = u32;
    type HRESULT = i32;

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    const DWMWA_CLOAKED: u32 = 14;
    const MAX_WINDOWS: usize = 128;

    #[repr(C)]
    #[derive(Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(HWND, LPARAM) -> BOOL,
            l_param: LPARAM,
        ) -> BOOL;
        fn IsWindowVisible(hwnd: HWND) -> BOOL;
        fn IsIconic(hwnd: HWND) -> BOOL;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> BOOL;
        fn GetClassNameW(hwnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
        fn GetWindowTextW(hwnd: HWND, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn GetWindowLongW(hwnd: HWND, n_index: i32) -> i32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dw_attribute: DWORD,
            pv_attribute: *mut c_void,
            cb_attribute: DWORD,
        ) -> HRESULT;
    }

    struct EnumContext {
        desktop: Rect,
        windows: Vec<Rect>,
    }

    fn read_wide_string<F: FnOnce(&mut [u16]) -> i32>(filler: F) -> String {
        let mut buf = [0u16; 128];
        let len = filler(&mut buf);
        if len <= 0 {
            return String::new();
        }
        let n = (len as usize).min(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` 由 `enumerate` 传入有效的 `&mut EnumContext` 指针且存活于整次 `EnumWindows` 调用期间。
        let ctx = unsafe { &mut *(lparam as *mut EnumContext) };
        if ctx.windows.len() >= MAX_WINDOWS {
            return 0;
        }

        // SAFETY: 标准 Win32 句柄查询函数，即使句柄刚销毁也会安全返回 0。
        if unsafe { IsWindowVisible(hwnd) } == 0 || unsafe { IsIconic(hwnd) } != 0 {
            return 1;
        }

        let mut cloaked: u32 = 0;
        // SAFETY: 查询 `DWMWA_CLOAKED`，输出缓冲区大小精确为 `size_of::<u32>()`。
        let cloaked_hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                core::mem::size_of::<u32>() as u32,
            )
        };
        if cloaked_hr == 0 && cloaked != 0 {
            return 1;
        }

        let class_name = read_wide_string(|buf| unsafe {
            // SAFETY: 缓冲区长度精确为 `buf.len()`。
            GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32)
        });
        if matches!(
            class_name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_InputSwitchTopLevelWindow"
                | "EdgeUiInputTopWndClass"
                | "DummyDwmListenerWindow"
                | "ForegroundStaging"
        ) {
            return 1;
        }

        let title = read_wide_string(|buf| unsafe {
            // SAFETY: 缓冲区长度精确为 `buf.len()`。
            GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32)
        });
        if title == "SnapPin 截图" {
            return 1;
        }

        // SAFETY: 查询扩展样式以跳过浮动工具小窗，但保留任务栏方便整条快速截取。
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0
            && class_name != "Shell_TrayWnd"
            && class_name != "Shell_SecondaryTrayWnd"
        {
            return 1;
        }

        let mut frame = RECT::default();
        // SAFETY: `frame` 为合法对齐的 `RECT`，优先读 DWM 不含隐形阴影边的实际边框，失败再回退 `GetWindowRect`。
        let dwm_ok = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                core::mem::size_of::<RECT>() as u32,
            )
        } == 0;
        if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut frame) } == 0 {
            return 1;
        }

        let raw = Rect {
            x: i64::from(frame.left),
            y: i64::from(frame.top),
            w: i64::from(frame.right) - i64::from(frame.left),
            h: i64::from(frame.bottom) - i64::from(frame.top),
        };
        if let Some(clipped) = clip_window_to_desktop(raw, ctx.desktop) {
            if ctx.windows.last() != Some(&clipped) {
                ctx.windows.push(clipped);
            }
        }
        1
    }

    pub fn enumerate(desktop: Rect) -> Vec<Rect> {
        let mut ctx = EnumContext {
            desktop,
            windows: Vec::with_capacity(32),
        };
        // SAFETY: 同步枚举顶层窗口，回调内仅读写局部变量 `ctx` 后即结束。
        unsafe {
            let _ = EnumWindows(enum_cb, (&mut ctx as *mut EnumContext) as LPARAM);
        }
        ctx.windows
    }
}

fn enumerate_visible_windows(metas: &[MonitorMeta]) -> Vec<Rect> {
    let desktop = desktop_bounding_rect(metas);
    if desktop.w <= 0 || desktop.h <= 0 {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        win_windows::enumerate(desktop)
    }
    #[cfg(not(windows))]
    {
        let _ = desktop;
        Vec::new()
    }
}

/// 枚举显示器（位置 / 物理尺寸 / 缩放）。
fn monitor_layout() -> Result<Vec<MonitorMeta>, String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败：{e}"))?;
    monitor_metas(&monitors)
}

fn overlay_labels(app: &AppHandle) -> Vec<String> {
    app.webview_windows()
        .keys()
        .filter(|label| label.starts_with(CAPTURE_PREFIX))
        .cloned()
        .collect()
}

/// 建一个常驻的遮罩窗口（隐藏状态）。
fn build_overlay(app: &AppHandle, meta: &MonitorMeta) -> Result<(), String> {
    let label = format!("{CAPTURE_PREFIX}{}", meta.index);
    let scale = if meta.scale > 0.0 { meta.scale } else { 1.0 };
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title("SnapPin 截图")
        .additional_browser_args(crate::BROWSER_ARGS)
        .inner_size(
            f64::from(meta.w) / f64::from(scale),
            f64::from(meta.h) / f64::from(scale),
        )
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .focused(false)
        .maximizable(false)
        .minimizable(false)
        .build()
        .map_err(|e| format!("创建截图遮罩窗口失败：{e}"))?;
    let _ = window.set_resizable(false);
    apply_overlay_geometry(&window, meta);
    Ok(())
}

/// 把遮罩窗口贴回对应显示器的桌面物理矩形。
fn apply_overlay_geometry(window: &WebviewWindow, meta: &MonitorMeta) {
    let _ = window.set_position(PhysicalPosition::new(meta.x, meta.y));
    let _ = window.set_size(PhysicalSize::new(meta.w, meta.h));
}

/// 核对每个遮罩窗口当前是否真的贴在各自显示器上。
///
/// 只比对枚举出的布局不够：副屏从桌面拓扑里消失时（RDP 单屏接入、显示器断电、
/// 切换「仅电脑屏幕」），Windows 会把这个屏的遮罩窗口挪回主屏；拓扑恢复后枚举结果
/// 与缓存布局一模一样，`ensure_overlays_for_metas` 会误判「无需处理」而直接返回，
/// 副屏遮罩就一直叠在主屏上 —— 表现为「只有主屏有遮罩，重启软件才恢复」。
///
/// 尺寸用 `inner_size()`：`set_size` 映射到 `set_inner_size`，二者才是精确互逆；
/// `outer_size()` 会带上无边框窗口的不可见边距。
fn overlays_geometry_matches(app: &AppHandle, metas: &[MonitorMeta]) -> bool {
    metas.iter().all(|meta| {
        let Some(window) = app.get_webview_window(&format!("{CAPTURE_PREFIX}{}", meta.index))
        else {
            return false;
        };
        let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
            return false;
        };
        pos.x == meta.x && pos.y == meta.y && size.width == meta.w && size.height == meta.h
    })
}

fn layout_slots(metas: &[MonitorMeta]) -> Vec<OverlaySlot> {
    metas
        .iter()
        .map(|meta| OverlaySlot {
            index: meta.index,
            x: meta.x,
            y: meta.y,
            w: meta.w,
            h: meta.h,
            scale_milli: (meta.scale * 1000.0).round().max(0.0) as u32,
        })
        .collect()
}

/// 保证每个显示器都有一个常驻遮罩窗口（隐藏），布局变化时重建。
///
/// 遮罩 webview 常驻是「按热键后遮罩立刻出现」的关键：临时建窗要等页面首次
/// 加载（开发构建下 1 秒以上），常驻窗口只需要换一张图再 show。
pub(crate) fn ensure_overlays(app: &AppHandle) -> Result<Vec<MonitorMeta>, String> {
    let state = app.state::<AppState>();
    let _guard = state
        .capture_lock
        .lock()
        .map_err(|_| "抓屏锁被污染".to_string())?;
    ensure_overlays_locked(app)
}

fn ensure_overlays_locked(app: &AppHandle) -> Result<Vec<MonitorMeta>, String> {
    let metas = monitor_layout()?;
    ensure_overlays_for_metas(app, &metas)?;
    Ok(metas)
}

fn ensure_overlays_for_metas(app: &AppHandle, metas: &[MonitorMeta]) -> Result<(), String> {
    let slots = layout_slots(metas);
    let mut want: Vec<String> = metas
        .iter()
        .map(|meta| format!("{CAPTURE_PREFIX}{}", meta.index))
        .collect();
    want.sort();
    let mut have = overlay_labels(app);
    have.sort();
    let layout_matches = app
        .state::<AppState>()
        .overlay_layout
        .lock()
        .map(|current| *current == slots)
        .unwrap_or(false);
    // 光比对枚举布局不够：副屏从桌面拓扑里消失时（RDP 单屏接入、显示器断电、
    // 切换「仅电脑屏幕」），Windows 会把这个屏的遮罩窗口收回主屏；拓扑恢复后枚举
    // 结果与缓存布局一模一样，只看这两项会误判「无需处理」而直接返回，副屏遮罩就
    // 一直叠在主屏上 —— 表现为「只有主屏有遮罩，重启软件才恢复」。
    //
    // 必须重建而不是原地 set_position/set_size：跨屏搬迁后 WebView2 的缩放上下文
    // 仍是旧屏的，窗口几何改对了但冻结帧会画成错误比例。重建让 webview 直接在新的
    // 显示器上创建，与启动时的路径一致。
    if have == want && layout_matches && overlays_geometry_matches(app, metas) {
        return Ok(());
    }

    for label in have {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.destroy();
        }
    }
    wait_overlays_closed(app, 1200);
    for meta in metas {
        build_overlay(app, meta)?;
    }
    if let Ok(mut current) = app.state::<AppState>().overlay_layout.lock() {
        *current = slots;
    }
    Ok(())
}

/// 抓屏并通知各遮罩拉取原始 RGBA 冻结帧（后台线程执行）。
///
/// 先确保屏幕无遮罩再单次枚举显示器并第一时间抓屏，最后在窗口隐藏态
/// 通过二进制 IPC 把原始 RGBA 像素交给前端绘入离屏画布，集齐所有屏后统一显示。
fn push_capture(app: &AppHandle, entry: Option<u128>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _capture_guard = state
        .capture_lock
        .lock()
        .map_err(|_| "抓屏锁被污染".to_string())?;
    let seq = next_capture_seq();
    profile_at(entry, seq, "entry", None);
    profile(seq, "lock_acquired", None);
    // 1. 遮罩当前处于可见态时才需要立即隐藏并等合成器落帧，常规路径直接抓屏。
    let settle = state
        .overlays_revealed
        .load(std::sync::atomic::Ordering::SeqCst);
    hide_overlay_windows(app);
    if settle {
        std::thread::sleep(std::time::Duration::from_millis(HIDE_SETTLE_MS));
    }
    // 2. 读取布局元数据并在作用域线程里并发抓屏与枚举桌面可见窗口，把耗时压到最慢单屏。
    profile(seq, "layout_begin", None);
    let metas = monitor_layout()?;
    profile(seq, "layout_end", None);
    let (captured, windows) = std::thread::scope(|scope| {
        let win_handle = scope.spawn(|| {
            profile(seq, "windows_begin", None);
            let windows = enumerate_visible_windows(&metas);
            profile(seq, "windows_end", None);
            windows
        });
        let handles: Vec<_> = metas
            .iter()
            .map(|meta| {
                let (index, mx, my, mw, mh, mscale) =
                    (meta.index, meta.x, meta.y, meta.w, meta.h, meta.scale);
                scope.spawn(move || {
                    let cx = mx.saturating_add((mw / 2) as i32);
                    let cy = my.saturating_add((mh / 2) as i32);
                    let monitor = xcap::Monitor::from_point(cx, cy)
                        .map_err(|e| format!("定位显示器 {index} 失败：{e}"))?;
                    profile(seq, "capture_begin", Some(index));
                    let image = monitor
                        .capture_image()
                        .map_err(|e| format!("截取显示器 {index} 失败：{e}"))?;
                    profile(seq, "capture_end", Some(index));
                    let scale = monitor.scale_factor().unwrap_or(mscale);
                    Ok((index, image, scale, mx, my))
                })
            })
            .collect();
        let caps: Vec<Result<(usize, image::RgbaImage, f32, i32, i32), String>> = handles
            .into_iter()
            .enumerate()
            .map(|(index, handle)| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(format!("截取显示器 {index} 线程异常")))
            })
            .collect();
        let wins = win_handle.join().unwrap_or_default();
        (caps, wins)
    });
    let mut jobs: Vec<(String, u32, u32, f32, i32, i32)> = Vec::with_capacity(metas.len());
    {
        let mut captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        captures.clear();
        for res in captured {
            let (slot, image, scale, origin_x, origin_y) = res?;
            let (width, height) = (image.width(), image.height());
            let raw = std::sync::Arc::new(image.into_raw());
            captures.insert(
                slot.to_string(),
                CaptureSession {
                    seq,
                    raw,
                    width,
                    height,
                    scale,
                    origin_x,
                    origin_y,
                },
            );
            jobs.push((slot.to_string(), width, height, scale, origin_x, origin_y));
        }
    }
    if let Ok(mut stored_windows) = state.capture_windows.lock() {
        *stored_windows = windows.clone();
    }
    let monitors: Vec<MonitorRect> = jobs
        .iter()
        .map(
            |(monitor, width, height, scale, origin_x, origin_y)| MonitorRect {
                monitor: monitor.clone(),
                x: *origin_x,
                y: *origin_y,
                w: *width,
                h: *height,
                scale: *scale,
            },
        )
        .collect();

    // 3. 校验常驻遮罩是否与当前显示器布局一致（未变更时微秒级跳过）。
    profile(seq, "validate_begin", None);
    ensure_overlays_for_metas(app, &metas)?;
    profile(seq, "validate_end", None);

    // 4. 重置多屏同步屏障，先唤醒遮罩窗口以激活 GPU 合成器（视觉仍为透明），再派发 capture-start。
    let barrier_labels: Vec<String> = jobs
        .iter()
        .map(|(monitor, ..)| format!("{CAPTURE_PREFIX}{monitor}"))
        .collect();
    if let Ok(mut barrier) = state.overlay_barrier.lock() {
        barrier.reset(seq, barrier_labels.iter().cloned());
    }
    let wake_app = app.clone();
    let wake_labels = barrier_labels;
    let _ = app.run_on_main_thread(move || wake_overlays_for_paint(&wake_app, &wake_labels));
    for (monitor, width, height, scale, origin_x, origin_y) in &jobs {
        let index = monitor.parse().ok();
        profile(seq, "dispatch_begin", index);
        let _ = app.emit_to(
            tauri::EventTarget::webview_window(format!("{CAPTURE_PREFIX}{monitor}")),
            "capture-start",
            CaptureStart {
                seq,
                width: *width,
                height: *height,
                scale: *scale,
                origin_x: *origin_x,
                origin_y: *origin_y,
                monitors: monitors.clone(),
                windows: windows.clone(),
            },
        );
        profile(seq, "dispatch_end", index);
    }

    // 5. 遮罩揭示后再兜底抢焦点，避免极快按 Esc 后把隐藏窗口拉回焦点。
    let focus_app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if !is_seq_active(&focus_app, seq) {
            return;
        }
        let revealed = focus_app
            .try_state::<AppState>()
            .map(|s| {
                s.overlays_revealed
                    .load(std::sync::atomic::Ordering::SeqCst)
            })
            .unwrap_or(false);
        if revealed {
            focus_overlay_at_cursor(&focus_app);
        }
    });

    // 6. 兜底：若某个遮罩 600ms 内未回报就绪，则在主线程一次性强制揭示全部遮罩，
    //    避免单屏卡顿导致副屏先出、主屏长时间不现或整轮失联。
    let fallback = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        if !is_seq_active(&fallback, seq) {
            return;
        }
        let labels = fallback.try_state::<AppState>().and_then(|state| {
            state
                .overlay_barrier
                .lock()
                .ok()
                .and_then(|mut barrier| barrier.force_show(seq))
        });
        if let Some(labels) = labels {
            profile(seq, "reveal_timeout", None);
            let handle = fallback.clone();
            let _ = fallback.run_on_main_thread(move || reveal_all_overlays(&handle, seq, &labels));
        }
    });

    Ok(())
}

/// 在主线程以鼠标穿透、无焦点方式唤醒全部遮罩，促使 WebView2 合成器立即上传 GPU 纹理。
fn wake_overlays_for_paint(app: &AppHandle, labels: &[String]) {
    for label in labels {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.set_ignore_cursor_events(true);
            let _ = window.show();
            let _ = window.set_always_on_top(true);
        }
    }
}

/// 在主线程一次性揭示全部遮罩（关掉鼠标穿透并翻转 opacity 为 1）并聚焦光标所在屏。
fn reveal_all_overlays(app: &AppHandle, seq: u64, labels: &[String]) {
    profile(seq, "reveal_begin", None);
    if let Some(state) = app.try_state::<AppState>() {
        state
            .overlays_revealed
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    for label in labels {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.set_ignore_cursor_events(false);
            let _ = window.show();
            let _ = window.set_always_on_top(true);
        }
        let _ = app.emit_to(
            tauri::EventTarget::webview_window(label),
            "capture-reveal",
            CaptureReveal { seq },
        );
    }
    focus_overlay_at_cursor(app);
    profile(seq, "reveal_end", None);
}

/// 隐藏所有遮罩窗口并清空后端会话（不通知前端清理，用于新一轮抓屏前）。
fn hide_overlay_windows(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state
            .overlays_revealed
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut captures) = state.captures.lock() {
            captures.clear();
        }
        if let Ok(mut windows) = state.capture_windows.lock() {
            windows.clear();
        }
        if let Ok(mut barrier) = state.overlay_barrier.lock() {
            barrier.clear();
        }
    }
    for label in overlay_labels(app) {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.set_ignore_cursor_events(false);
            let _ = window.hide();
        }
    }
}

/// 先刷一帧透明并释放前端大图内存，60ms 后再真正 hide 窗口，防止下次唤醒闪出旧帧。
pub fn hide_overlays(app: &AppHandle) -> Result<(), String> {
    let seq = CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst);
    if let Some(state) = app.try_state::<AppState>() {
        state
            .overlays_revealed
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut captures) = state.captures.lock() {
            captures.clear();
        }
        if let Ok(mut windows) = state.capture_windows.lock() {
            windows.clear();
        }
        if let Ok(mut barrier) = state.overlay_barrier.lock() {
            barrier.clear();
        }
    }
    for label in overlay_labels(app) {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.set_ignore_cursor_events(true);
        }
        let _ = app.emit_to(
            tauri::EventTarget::webview_window(label),
            "capture-clear",
            CaptureClear { seq },
        );
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let still_idle = CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst) == seq
            && handle
                .try_state::<AppState>()
                .and_then(|state| state.captures.lock().ok().map(|c| c.is_empty()))
                .unwrap_or(false);
        if !still_idle {
            return;
        }
        let app_ref = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            for label in overlay_labels(&app_ref) {
                if let Some(window) = app_ref.get_webview_window(&label) {
                    let _ = window.hide();
                    let _ = window.set_ignore_cursor_events(false);
                }
            }
        });
    });
    Ok(())
}

#[cfg(test)]
pub(crate) fn clamp_rect(rect: Rect, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let max_w = i64::from(width);
    let max_h = i64::from(height);
    let x0 = rect.x.clamp(0, max_w);
    let y0 = rect.y.clamp(0, max_h);
    let x1 = rect.x.saturating_add(rect.w).clamp(0, max_w);
    let y1 = rect.y.saturating_add(rect.h).clamp(0, max_h);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some((x0 as u32, y0 as u32, w as u32, h as u32))
}

/// 同步当前选区到其他屏幕遮罩：坐标为桌面物理像素。
#[tauri::command]
pub fn sync_capture_selection(app: AppHandle, payload: CaptureSelectionSync) -> Result<(), String> {
    if !is_seq_active(&app, payload.seq) {
        return Ok(());
    }
    for label in overlay_labels(&app) {
        if label.strip_prefix(CAPTURE_PREFIX) == Some(payload.owner.as_str()) {
            continue;
        }
        let _ = app.emit_to(
            tauri::EventTarget::webview_window(label),
            "capture-selection",
            payload.clone(),
        );
    }
    Ok(())
}

/// 传输原始 RGBA；支持浏览器原生解压时用快速 zlib 压缩，保留后端原图供裁剪。
#[tauri::command]
pub async fn get_capture_raw(
    app: AppHandle,
    monitor: String,
    seq: u64,
    deflate: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let raw = {
        let state = app.state::<AppState>();
        let captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        let session = captures
            .get(&monitor)
            .ok_or_else(|| "截图会话已结束".to_string())?;
        if session.seq != seq {
            return Err("截图会话已更新".to_string());
        }
        session.raw.clone()
    };
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let index = monitor.parse().ok();
        use std::io::Write;
        profile(seq, "encode_begin", index);
        let bytes = if deflate == Some(true) {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(&raw)?;
            encoder.finish()?
        } else {
            (*raw).clone()
        };
        profile(seq, "encode_end", index);
        Ok::<_, std::io::Error>(bytes)
    })
    .await
    .map_err(|e| format!("读取冻结图数据异常：{e}"))?
    .map_err(|e| format!("压缩冻结图失败：{e}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// 读取当前显示器活跃会话元数据（用于窗口热重建后的首次初始化）。
#[tauri::command]
pub fn get_capture_meta(app: AppHandle, monitor: String) -> Result<CaptureStart, String> {
    let state = app.state::<AppState>();
    let (seq, width, height, scale, origin_x, origin_y, mut monitors) = {
        let captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        let session = captures
            .get(&monitor)
            .ok_or_else(|| "截图会话已结束".to_string())?;
        let monitors: Vec<MonitorRect> = captures
            .iter()
            .map(|(key, cap)| MonitorRect {
                monitor: key.clone(),
                x: cap.origin_x,
                y: cap.origin_y,
                w: cap.width,
                h: cap.height,
                scale: cap.scale,
            })
            .collect();
        (
            session.seq,
            session.width,
            session.height,
            session.scale,
            session.origin_x,
            session.origin_y,
            monitors,
        )
    };
    monitors.sort_by_key(|m| m.monitor.parse::<usize>().unwrap_or(usize::MAX));
    let windows = state
        .capture_windows
        .lock()
        .map(|w| w.clone())
        .unwrap_or_default();
    Ok(CaptureStart {
        seq,
        width,
        height,
        scale,
        origin_x,
        origin_y,
        monitors,
        windows,
    })
}

/// 前端遮罩暗底就绪后汇报：集齐本轮全部遮罩后一次性统一显示，避免各屏先后闪烁。
/// 贴图窗口无 `seq`，直接显示并聚焦。
#[tauri::command]
pub fn overlay_ready(app: AppHandle, label: String, seq: Option<u64>) -> Result<(), String> {
    if !label.starts_with(CAPTURE_PREFIX) {
        let window = app
            .get_webview_window(&label)
            .ok_or_else(|| format!("窗口 {label} 不存在"))?;
        window.show().map_err(|e| format!("显示窗口失败：{e}"))?;
        let _ = window.set_always_on_top(true);
        window
            .set_focus()
            .map_err(|e| format!("聚焦窗口失败：{e}"))?;
        return Ok(());
    }

    let Some(seq) = seq.filter(|&s| is_seq_active(&app, s)) else {
        return Ok(());
    };
    let index = label
        .strip_prefix(CAPTURE_PREFIX)
        .and_then(|s| s.parse().ok());
    profile(seq, "ready", index);
    let ready_labels = {
        let state = app.state::<AppState>();
        let mut barrier = state
            .overlay_barrier
            .lock()
            .map_err(|_| "遮罩同步屏障锁被污染".to_string())?;
        barrier.mark_ready(seq, &label)
    };
    if let Some(labels) = ready_labels {
        reveal_all_overlays(&app, seq, &labels);
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_capture(app: AppHandle) -> Result<(), String> {
    hide_overlays(&app)
}

fn desktop_pin_origin(rect: Rect) -> PhysicalPosition<i32> {
    PhysicalPosition::new(
        rect.x.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        rect.y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
    )
}

/// 按桌面物理像素矩形跨所有屏幕原始抓图无损拼接原图，并返回主锚点显示器缩放比例。
pub(crate) fn composite_desktop_rect(
    captures: &std::collections::HashMap<String, CaptureSession>,
    rect: Rect,
) -> Result<(RgbaImage, f32), String> {
    if captures.is_empty() {
        return Err("截图会话已结束".to_string());
    }
    if rect.w <= 0 || rect.h <= 0 {
        return Err("选区无效（宽或高为 0）".to_string());
    }
    let out_w = u32::try_from(rect.w).map_err(|_| "选区宽度溢出".to_string())?;
    let out_h = u32::try_from(rect.h).map_err(|_| "选区高度溢出".to_string())?;
    let rect_right = rect.x.saturating_add(rect.w);
    let rect_bottom = rect.y.saturating_add(rect.h);

    let mut out = RgbaImage::new(out_w, out_h);
    let dst_stride = (out_w as usize) * 4;
    let dst_buf = out.as_mut();

    let mut any_overlap = false;
    let mut best_area: i64 = 0;
    let mut anchor_at_origin = false;
    let mut anchor_scale: Option<f32> = None;

    for session in captures.values() {
        let expected_len = (session.width as usize)
            .checked_mul(session.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "冻结图尺寸溢出".to_string())?;
        if session.raw.len() != expected_len {
            return Err("冻结图数据长度异常".to_string());
        }

        let mx0 = i64::from(session.origin_x);
        let my0 = i64::from(session.origin_y);
        let mx1 = mx0.saturating_add(i64::from(session.width));
        let my1 = my0.saturating_add(i64::from(session.height));

        let ix0 = rect.x.max(mx0);
        let iy0 = rect.y.max(my0);
        let ix1 = rect_right.min(mx1);
        let iy1 = rect_bottom.min(my1);
        if ix1 <= ix0 || iy1 <= iy0 {
            continue;
        }

        any_overlap = true;
        let area = (ix1 - ix0).saturating_mul(iy1 - iy0);
        let contains_origin = rect.x >= mx0 && rect.x < mx1 && rect.y >= my0 && rect.y < my1;
        if contains_origin {
            anchor_at_origin = true;
            anchor_scale = Some(session.scale);
        } else if !anchor_at_origin && (anchor_scale.is_none() || area > best_area) {
            best_area = area;
            anchor_scale = Some(session.scale);
        }

        let copy_w = (ix1 - ix0) as usize;
        let copy_h = (iy1 - iy0) as usize;
        let src_x = (ix0 - mx0) as usize;
        let src_y = (iy0 - my0) as usize;
        let dst_x = (ix0 - rect.x) as usize;
        let dst_y = (iy0 - rect.y) as usize;
        let src_stride = (session.width as usize) * 4;
        let row_bytes = copy_w * 4;

        for row in 0..copy_h {
            let src_off = (src_y + row) * src_stride + src_x * 4;
            let dst_off = (dst_y + row) * dst_stride + dst_x * 4;
            dst_buf[dst_off..dst_off + row_bytes]
                .copy_from_slice(&session.raw[src_off..src_off + row_bytes]);
        }
    }

    if !any_overlap {
        return Err("选区不在任何显示器范围内".to_string());
    }

    Ok((out, anchor_scale.unwrap_or(1.0)))
}

#[tauri::command]
pub async fn finish_capture(
    app: AppHandle,
    rect: Rect,
    png_base64: String,
    overlay_only: bool,
    action: String,
    save_path: Option<String>,
) -> Result<(), String> {
    if action == "save" {
        let path = save_path
            .as_deref()
            .ok_or_else(|| "未提供保存路径".to_string())?;
        validate_png_path(path)?;
    }

    let (crop, scale) = {
        let state = app.state::<AppState>();
        let captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        composite_desktop_rect(&captures, rect)?
    };
    let original_png = if action == "pin" {
        encode_png(&crop)?
    } else {
        Vec::new()
    };

    let annotated = if png_base64.trim().is_empty() {
        crop
    } else {
        match decode_b64(&png_base64).and_then(|bytes| decode_png(&bytes)) {
            Ok(overlay) if overlay_only => {
                let mut base = crop;
                image::imageops::overlay(&mut base, &overlay, 0, 0);
                base
            }
            Ok(flat) => flat,
            Err(err) => {
                eprintln!("标注图解码失败，回退为原图拼接：{err}");
                crop
            }
        }
    };
    let (aw, ah) = (annotated.width(), annotated.height());
    let annotated_png = if matches!(action.as_str(), "pin" | "save") {
        encode_png(&annotated)?
    } else {
        Vec::new()
    };

    match action.as_str() {
        "copy" => clipboard::set_rgba(&annotated)?,
        "save" => {
            if let Some(path) = save_path {
                std::fs::write(&path, &annotated_png).map_err(|e| format!("写入文件失败：{e}"))?;
            }
        }
        "pin" => {
            // 建窗必须离开主线程，否则会自锁卡死整个应用。
            let handle = app.clone();
            let pos = desktop_pin_origin(rect);
            tauri::async_runtime::spawn_blocking(move || {
                crate::pin::create_pin_window(
                    &handle,
                    annotated_png,
                    original_png,
                    aw,
                    ah,
                    scale,
                    Some(pos),
                )
            })
            .await
            .map_err(|e| format!("创建贴图任务异常：{e}"))??;
        }
        _ => {}
    }

    hide_overlays(&app)
}

#[tauri::command]
pub fn write_png(path: String, png_base64: String) -> Result<(), String> {
    validate_png_path(&path)?;
    let bytes = decode_b64(&png_base64)?;
    decode_png(&bytes)?;
    std::fs::write(&path, bytes).map_err(|e| format!("写入文件失败：{e}"))
}

/// 按桌面物理选区拼接并编码原图（供 OCR 使用）。
pub(crate) fn cropped_original(app: &AppHandle, rect: Rect) -> Result<Vec<u8>, String> {
    let (crop, _) = {
        let state = app.state::<AppState>();
        let captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        composite_desktop_rect(&captures, rect)?
    };
    encode_png(&crop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_rect_trims_to_monitor() {
        let rect = Rect {
            x: -10,
            y: 5,
            w: 200,
            h: 100,
        };
        assert_eq!(clamp_rect(rect, 1920, 1080), Some((0, 5, 190, 100)));
    }

    #[test]
    fn clamp_rect_rejects_empty() {
        let rect = Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 10,
        };
        assert_eq!(clamp_rect(rect, 100, 100), None);
        let rect = Rect {
            x: 50,
            y: 50,
            w: 100,
            h: 100,
        };
        assert_eq!(clamp_rect(rect, 100, 100), Some((50, 50, 50, 50)));
    }

    #[test]
    fn decode_b64_accepts_data_url() {
        let raw = base64::engine::general_purpose::STANDARD.encode(b"abc");
        assert_eq!(
            decode_b64(&format!("data:image/png;base64,{raw}")).unwrap(),
            b"abc"
        );
    }

    #[test]
    fn validate_png_path_checks_extension() {
        assert!(validate_png_path(r"C:\tmp\shot.png").is_ok());
        assert!(validate_png_path(r"C:\tmp\shot.PNG").is_ok());
        assert!(validate_png_path(r"C:\tmp\shot.txt").is_err());
        assert!(validate_png_path(r"C:\tmp\shot.exe").is_err());
        assert!(validate_png_path(r"C:\tmp\shot").is_err());
    }

    #[test]
    fn overlay_slot_detects_layout_changes() {
        let a = layout_slots(&[MonitorMeta {
            index: 0,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            scale: 1.25,
        }]);
        let same = layout_slots(&[MonitorMeta {
            index: 0,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            scale: 1.25,
        }]);
        let moved = layout_slots(&[MonitorMeta {
            index: 0,
            x: 1920,
            y: 0,
            w: 2560,
            h: 1440,
            scale: 1.25,
        }]);
        let resized = layout_slots(&[MonitorMeta {
            index: 0,
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            scale: 1.25,
        }]);
        let rescaled = layout_slots(&[MonitorMeta {
            index: 0,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            scale: 1.5,
        }]);
        assert_eq!(a, same);
        assert_ne!(a, moved);
        assert_ne!(a, resized);
        assert_ne!(a, rescaled);
    }

    #[test]
    fn overlay_barrier_waits_for_all_monitors_and_shows_once() {
        let mut barrier = crate::state::OverlayBarrier::default();
        barrier.reset(10, ["capture-0".to_string(), "capture-1".to_string()]);

        assert!(barrier.mark_ready(10, "capture-0").is_none());
        assert!(barrier.mark_ready(9, "capture-1").is_none());
        assert!(barrier.mark_ready(10, "capture-0").is_none());

        let shown = barrier
            .mark_ready(10, "capture-1")
            .expect("all monitors ready");
        assert_eq!(shown.len(), 2);
        assert!(shown.contains(&"capture-0".to_string()));
        assert!(shown.contains(&"capture-1".to_string()));

        assert!(barrier.mark_ready(10, "capture-0").is_none());
        assert!(barrier.force_show(10).is_none());

        barrier.reset(11, ["capture-0".to_string(), "capture-1".to_string()]);
        assert!(barrier.mark_ready(11, "capture-1").is_none());
        let forced = barrier.force_show(11).expect("timeout force show");
        assert_eq!(forced.len(), 2);
        assert!(barrier.force_show(11).is_none());
    }

    #[test]
    fn desktop_pin_origin_handles_negative_secondary_monitor() {
        assert_eq!(
            desktop_pin_origin(Rect {
                x: 120,
                y: 80,
                w: 100,
                h: 50,
            }),
            PhysicalPosition::new(120, 80)
        );
        assert_eq!(
            desktop_pin_origin(Rect {
                x: -2260,
                y: 140,
                w: 400,
                h: 300,
            }),
            PhysicalPosition::new(-2260, 140)
        );
    }

    #[test]
    fn composite_desktop_rect_stitches_two_monitors() {
        let mut captures = std::collections::HashMap::new();
        // 左屏 [-4, 0, 4x2] 全红色，右屏 [0, 0, 4x2] 全蓝色，各自跨不同原点与缩放。
        let left_raw = vec![255, 0, 0, 255].repeat(8);
        let right_raw = vec![0, 0, 255, 255].repeat(8);
        captures.insert(
            "0".to_string(),
            CaptureSession {
                seq: 1,
                raw: std::sync::Arc::new(left_raw),
                width: 4,
                height: 2,
                scale: 1.0,
                origin_x: -4,
                origin_y: 0,
            },
        );
        captures.insert(
            "1".to_string(),
            CaptureSession {
                seq: 1,
                raw: std::sync::Arc::new(right_raw),
                width: 4,
                height: 2,
                scale: 1.5,
                origin_x: 0,
                origin_y: 0,
            },
        );

        let (img, scale) = composite_desktop_rect(
            &captures,
            Rect {
                x: -2,
                y: 0,
                w: 4,
                h: 2,
            },
        )
        .expect("cross-monitor stitch succeeds");

        assert_eq!(scale, 1.0);
        assert_eq!((img.width(), img.height()), (4, 2));
        for y in 0..2 {
            assert_eq!(img.get_pixel(0, y).0, [255, 0, 0, 255]);
            assert_eq!(img.get_pixel(1, y).0, [255, 0, 0, 255]);
            assert_eq!(img.get_pixel(2, y).0, [0, 0, 255, 255]);
            assert_eq!(img.get_pixel(3, y).0, [0, 0, 255, 255]);
        }
    }

    #[test]
    fn clip_window_to_desktop_trims_overhang_and_rejects_tiny() {
        let desktop = Rect {
            x: -1920,
            y: 0,
            w: 4480,
            h: 1440,
        };
        // 最大化窗口溢出桌面边界的部分会被整齐裁回，正常窗口保持不变。
        assert_eq!(
            clip_window_to_desktop(
                Rect {
                    x: -1928,
                    y: -8,
                    w: 1936,
                    h: 1096,
                },
                desktop
            ),
            Some(Rect {
                x: -1920,
                y: 0,
                w: 1928,
                h: 1088,
            })
        );
        // 过小窗口或完全在桌面外的窗口被忽略。
        assert_eq!(
            clip_window_to_desktop(
                Rect {
                    x: 100,
                    y: 100,
                    w: 16,
                    h: 40,
                },
                desktop
            ),
            None
        );
        assert_eq!(
            clip_window_to_desktop(
                Rect {
                    x: 5000,
                    y: 0,
                    w: 400,
                    h: 300,
                },
                desktop
            ),
            None
        );
    }
}
