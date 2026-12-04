use base64::Engine as _;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::clipboard;
use crate::state::{AppState, CaptureSession, OverlaySlot};

mod component_pick;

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

/// 快照里的一个顶层窗口：只在前端投影 `rect`，句柄与进程 ID 留在后端做身份复核。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowTarget {
    /// 裁剪到虚拟桌面后的矩形（命中测试与前端兜底都用它）。
    pub rect: Rect,
    /// 未裁剪的 DWM 边框：控件链查询前用它复核窗口没有移动。
    pub raw: Rect,
    pub hwnd: isize,
    pub pid: u32,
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

    use super::{Rect, WindowTarget, clip_window_to_desktop};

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
        fn IsWindow(hwnd: HWND) -> BOOL;
        fn GetWindowThreadProcessId(hwnd: HWND, l_process_id: *mut u32) -> u32;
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
        windows: Vec<WindowTarget>,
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

        let Some(raw) = raw_frame(hwnd) else {
            return 1;
        };
        let Some(clipped) = clip_window_to_desktop(raw, ctx.desktop) else {
            return 1;
        };
        // 同框窗口只保留 Z 序最靠前的那个（枚举按 Z 序自顶向下）。
        if ctx.windows.last().map(|target| &target.rect) == Some(&clipped) {
            return 1;
        }
        // 进程 ID 拿不到说明窗口正在销毁（枚举期竞态）：跳过，别让 pid=0 的条目
        // 在控件查询的身份复核里永远匹配不上。
        let Some(pid) = process_id(hwnd as isize) else {
            return 1;
        };
        ctx.windows.push(WindowTarget {
            rect: clipped,
            raw,
            hwnd: hwnd as isize,
            pid,
        });
        1
    }

    /// 读窗口的 DWM 实际边框（不含隐形阴影边），失败回退 `GetWindowRect`。
    fn raw_frame(hwnd: HWND) -> Option<Rect> {
        let mut frame = RECT::default();
        // SAFETY: `frame` 为合法对齐的 `RECT`，输出缓冲区大小精确为 `size_of::<RECT>()`。
        let dwm_ok = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                core::mem::size_of::<RECT>() as u32,
            )
        } == 0;
        if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut frame) } == 0 {
            return None;
        }
        Some(Rect {
            x: i64::from(frame.left),
            y: i64::from(frame.top),
            w: i64::from(frame.right) - i64::from(frame.left),
            h: i64::from(frame.bottom) - i64::from(frame.top),
        })
    }

    pub fn enumerate(desktop: Rect) -> Vec<WindowTarget> {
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

    /// 句柄是否仍指向一个真实窗口。
    pub fn is_window(hwnd: isize) -> bool {
        hwnd != 0
            // SAFETY: 标准句柄查询，无效句柄安全返回 0。
            && unsafe { IsWindow(hwnd as HWND) } != 0
    }

    /// 窗口当前所属进程 ID；句柄失效时返回 `None`。
    pub fn process_id(hwnd: isize) -> Option<u32> {
        let mut pid: u32 = 0;
        // SAFETY: 与 `is_window` 同一套标准句柄查询，输出缓冲区是合法 `u32`。
        let thread = unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
        (thread != 0 && pid != 0).then_some(pid)
    }

    /// 窗口当前未裁剪的边框：与快照里的 `raw` 比较即可判断它有没有移位。
    pub fn frame_rect(hwnd: isize) -> Option<Rect> {
        if hwnd == 0 {
            return None;
        }
        raw_frame(hwnd as HWND)
    }
}

fn enumerate_visible_windows(metas: &[MonitorMeta]) -> Vec<WindowTarget> {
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

/// 常驻遮罩：空闲时窗口保持显示（内容全透明、鼠标穿透），省掉每轮 `show()` 的合成开销。
fn resident_overlay() -> bool {
    std::env::var_os("SNAP_PIN_RESIDENT_OVERLAY").is_some_and(|value| value != "0")
}

/// 记录按下热键那一刻的前台窗口，遮罩收起后要把焦点还回去。
#[cfg(windows)]
fn foreground_hwnd() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.0.is_null()).then_some(hwnd.0 as isize)
}

#[cfg(not(windows))]
fn foreground_hwnd() -> Option<isize> {
    None
}

#[cfg(windows)]
fn restore_foreground(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SW_RESTORE,
        SetForegroundWindow, ShowWindow,
    };
    let target = HWND(hwnd as *mut _);
    unsafe {
        // 最小化的窗口先还原，否则 SetForegroundWindow 会被直接拒掉。
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        if SetForegroundWindow(target).as_bool() && GetForegroundWindow() == target {
            return true;
        }
        // 前台锁是进程级条件：把本线程挂到「当前前台窗口」所在线程的输入队列上，
        // 再置前台才会被受理；挂到目标窗口自己的线程上是无效的。
        let current_thread = GetCurrentThreadId();
        let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        if foreground_thread == 0 || foreground_thread == current_thread {
            return false;
        }
        if !AttachThreadInput(current_thread, foreground_thread, true).as_bool() {
            return false;
        }
        let _ = BringWindowToTop(target);
        let attached = SetForegroundWindow(target).as_bool();
        let _ = AttachThreadInput(current_thread, foreground_thread, false);
        attached && GetForegroundWindow() == target
    }
}

#[cfg(not(windows))]
fn restore_foreground(_hwnd: isize) -> bool {
    false
}

/// 当前前台窗口是否就是某个截图遮罩：是才需要把焦点还回去。
fn overlay_is_foreground(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        let Some(foreground) = foreground_hwnd() else {
            return false;
        };
        return overlay_labels(app).iter().any(|label| {
            app.get_webview_window(label)
                .and_then(|window| window.hwnd().ok())
                .is_some_and(|hwnd| hwnd.0 as isize == foreground)
        });
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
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
    if overlays_in_sync(app, metas) {
        return Ok(());
    }
    let slots = layout_slots(metas);
    let have = overlay_labels(app);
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
    // 新窗口是刚加载的空白页，屏上没有旧帧可言；不清掉会把下一轮拖进多余的沉降等待。
    let state = app.state::<AppState>();
    state
        .overlays_revealed
        .store(false, std::sync::atomic::Ordering::SeqCst);
    state
        .overlays_stale
        .store(false, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// 遮罩窗口是否都已经贴在当前枚举出的显示器上，且缓存布局与之一致。
///
/// 光比对枚举布局不够：副屏从桌面拓扑里消失时（RDP 单屏接入、显示器断电、
/// 切换「仅电脑屏幕」），Windows 会把这个屏的遮罩窗口收回主屏；拓扑恢复后枚举
/// 结果与缓存布局一模一样，只看这两项会误判「无需处理」而直接返回，副屏遮罩就
/// 一直叠在主屏上 —— 表现为「只有主屏有遮罩，重启软件才恢复」。
///
/// 必须重建而不是原地 set_position/set_size：跨屏搬迁后 WebView2 的缩放上下文
/// 仍是旧屏的，窗口几何改对了但冻结帧会画成错误比例。重建让 webview 直接在新的
/// 显示器上创建，与启动时的路径一致。
fn overlays_in_sync(app: &AppHandle, metas: &[MonitorMeta]) -> bool {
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
        .map(|current| *current == layout_slots(metas))
        .unwrap_or(false);
    have == want && layout_matches && overlays_geometry_matches(app, metas)
}

fn any_overlay_visible(app: &AppHandle) -> bool {
    overlay_labels(app).iter().any(|label| {
        app.get_webview_window(label)
            .and_then(|window| window.is_visible().ok())
            .unwrap_or(false)
    })
}

/// 空闲巡检：把「拓扑/几何失配 → 销毁重建」从热键路径挪到后台。
///
/// 显示器休眠-唤醒、扩展屏掉线再恢复时，Windows 会把遮罩窗口收回主屏；拓扑恢复后
/// 到下一次截图之间如果没人处理，重建就落在按热键那一瞬间 —— 销毁 + 建窗 + 页面
/// 首次加载要几百毫秒，表现为「长时间不用后第一次截图明显慢，接着再截就正常」。
/// 这里每隔 2 秒静默核对一次，连续两轮失配且距上次重建超过 20 秒才动手，
/// 避免显示器枚举抖动时反复销毁窗口。
pub(crate) fn spawn_overlay_watchdog(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            sync_overlays_when_idle(&app);
        }
    });
}

fn sync_overlays_when_idle(app: &AppHandle) {
    let state = app.state::<AppState>();
    // 抓屏进行中绝不碰窗口；遮罩正显示时更不动手，重建会让用户看着屏上闪一下。
    let Ok(_capture) = state.capture_lock.try_lock() else {
        return;
    };
    if any_overlay_visible(app) {
        return;
    }
    let Ok(metas) = monitor_layout() else {
        return;
    };
    if overlays_in_sync(app, &metas) {
        if let Ok(mut sync) = state.overlay_sync.lock() {
            sync.strikes = 0;
        }
        return;
    }
    let rebuild_due = match state.overlay_sync.lock() {
        Ok(mut sync) => {
            sync.strikes += 1;
            let cooled = sync
                .last_rebuild
                .map(|last| last.elapsed() >= std::time::Duration::from_secs(20))
                .unwrap_or(true);
            if sync.strikes >= 2 && cooled {
                sync.strikes = 0;
                sync.last_rebuild = Some(std::time::Instant::now());
                true
            } else {
                false
            }
        }
        Err(_) => false,
    };
    if !rebuild_due {
        return;
    }
    if let Err(err) = ensure_overlays_locked(app) {
        eprintln!("空闲巡检重建遮罩失败：{err}");
    }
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
    // 1. 只有遮罩上可能还留着旧帧时才需要隐藏并等合成器落帧；常驻模式下窗口本就可见且内容
    //    全透明，直接抓屏。同时记下此刻的前台窗口，遮罩收起后要把焦点还给它。
    let stale = state
        .overlays_revealed
        .load(std::sync::atomic::Ordering::SeqCst)
        || state
            .overlays_stale
            .load(std::sync::atomic::Ordering::SeqCst);
    // 上一轮遮罩若仍在前台（连按热键），此刻的「前台窗口」就是遮罩自己，
    // 存下来会把焦点还给一块透明遮罩，必须跳过，保留上一条真正的外部窗口。
    if !overlay_is_foreground(app) {
        if let Some(foreground) = foreground_hwnd() {
            state
                .overlay_return_focus
                .store(foreground, std::sync::atomic::Ordering::SeqCst);
        }
    }
    hide_overlay_windows(app, stale);
    if stale {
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
        *stored_windows = Some((seq, windows.clone()));
    }
    // 前端只拿矩形：句柄与进程 ID 留在后端复核窗口身份。
    let window_rects: Vec<Rect> = windows.iter().map(|target| target.rect).collect();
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

    // 4. 重置多屏同步屏障，先派发 capture-start 再唤醒遮罩窗口。
    // 两者都走 UI 线程：若先唤醒，抓屏窗口操作会占住主线程 40ms 以上，事件投递排在其后；
    // 先派发可让前端在窗口操作期间就开始收取像素。
    let barrier_labels: Vec<String> = jobs
        .iter()
        .map(|(monitor, ..)| format!("{CAPTURE_PREFIX}{monitor}"))
        .collect();
    if let Ok(mut barrier) = state.overlay_barrier.lock() {
        barrier.reset(seq, barrier_labels.iter().cloned());
    }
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
                windows: window_rects.clone(),
            },
        );
        profile(seq, "dispatch_end", index);
    }
    let wake_app = app.clone();
    let wake_labels = barrier_labels;
    // 闭包在主线程排队执行，可能晚于本轮取消或揭示：此时再 show + 鼠标穿透会让遮罩重现或不可拖选，
    // 因此执行时重新校验会话仍有效且尚未揭示。
    let _ = app.run_on_main_thread(move || {
        if !is_seq_active(&wake_app, seq) {
            return;
        }
        let revealed = wake_app
            .try_state::<AppState>()
            .map(|state| {
                state
                    .overlays_revealed
                    .load(std::sync::atomic::Ordering::SeqCst)
            })
            .unwrap_or(false);
        if revealed {
            return;
        }
        wake_overlays_for_paint(&wake_app, &wake_labels);
    });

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
            // 常驻遮罩本来就可见，再 show 一次只会白白触发合成器重传纹理。
            if !matches!(window.is_visible(), Ok(true)) {
                let _ = window.show();
            }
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
        state
            .overlays_stale
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // 本轮要收齐每个遮罩的「已刷透明」确认，才认为屏上无旧帧。
        if let Ok(mut barrier) = state.overlay_blank_barrier.lock() {
            barrier.reset(seq, labels.iter().cloned());
        }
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

/// 收起所有遮罩并清空后端会话（不通知前端清理，用于新一轮抓屏前）。
///
/// `force_hide` 为真表示遮罩上可能还有旧帧：必须真正隐藏并等合成器落帧。
/// 否则常驻模式下窗口保持可见，只把鼠标穿透打开。
fn hide_overlay_windows(app: &AppHandle, force_hide: bool) {
    if let Some(state) = app.try_state::<AppState>() {
        state
            .overlays_revealed
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if force_hide {
            state
                .overlays_stale
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        if let Ok(mut captures) = state.captures.lock() {
            captures.clear();
        }
        if let Ok(mut windows) = state.capture_windows.lock() {
            *windows = None;
        }
        if let Ok(mut barrier) = state.overlay_barrier.lock() {
            barrier.clear();
        }
        // 上一轮还在路上的透明确认一律作废，避免它替新一轮清掉 stale。
        if let Ok(mut barrier) = state.overlay_blank_barrier.lock() {
            barrier.clear();
        }
    }
    let hide = force_hide || !resident_overlay();
    for label in overlay_labels(app) {
        if let Some(window) = app.get_webview_window(&label) {
            if hide {
                let _ = window.set_ignore_cursor_events(false);
                let _ = window.hide();
            } else {
                let _ = window.set_ignore_cursor_events(true);
            }
        }
    }
}

/// 先刷一帧透明并释放前端大图内存，60ms 后再真正 hide 窗口，防止下次唤醒闪出旧帧。
///
/// 常驻模式下窗口不隐藏：此时必须把焦点还给按下热键前的窗口，否则这块全屏透明遮罩
/// 会继续持有键盘焦点，用户后续输入全部落空。
pub fn hide_overlays(app: &AppHandle) -> Result<(), String> {
    let seq = CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst);
    let labels = overlay_labels(app);
    let mut keep_visible = false;
    if let Some(state) = app.try_state::<AppState>() {
        state
            .overlays_revealed
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if resident_overlay() {
            // 遮罩不是前台时没有焦点风险，直接留着（这才是常驻模式省掉 show() 的地方）；
            // 它是前台就必须把焦点还回去，还不了宁可隐藏，绝不让透明遮罩继续吞键盘。
            keep_visible = if overlay_is_foreground(app) {
                let saved = state
                    .overlay_return_focus
                    .load(std::sync::atomic::Ordering::SeqCst);
                saved != 0 && restore_foreground(saved)
            } else {
                true
            };
        }
        if let Ok(mut captures) = state.captures.lock() {
            captures.clear();
        }
        if let Ok(mut windows) = state.capture_windows.lock() {
            *windows = None;
        }
        if let Ok(mut barrier) = state.overlay_barrier.lock() {
            barrier.clear();
        }
        // 窗口留着时 stale 只能靠确认清：按屏重置屏障，收齐后才认为屏上无旧帧。
        if let Ok(mut barrier) = state.overlay_blank_barrier.lock() {
            barrier.reset(seq, labels.iter().cloned());
        }
    }
    for label in labels {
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
        if keep_visible {
            // 窗口留着，前端刷成透明后回报 overlay_blanked 才清 stale。
            return;
        }
        let app_ref = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            // 校验必须在闭包真正执行时做：等待这 60ms 期间用户可能已经按下热键，
            // 此时新一轮可能正靠常驻快路径抓屏，旧闭包不得把它的窗口藏掉。
            let Some(state) = app_ref.try_state::<AppState>() else {
                return;
            };
            let still_idle = CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst) == seq
                && state
                    .captures
                    .lock()
                    .map(|captures| captures.is_empty())
                    .unwrap_or(false);
            if !still_idle {
                return;
            }
            for label in overlay_labels(&app_ref) {
                if let Some(window) = app_ref.get_webview_window(&label) {
                    let _ = window.hide();
                    let _ = window.set_ignore_cursor_events(false);
                }
            }
            // 隐藏落定之后才清 stale：屏上确实没有旧帧了，下一轮才能走快路径。
            state
                .overlays_stale
                .store(false, std::sync::atomic::Ordering::SeqCst);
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
        .ok()
        .and_then(|snapshot| {
            let (stored_seq, targets) = snapshot.as_ref()?;
            (*stored_seq == seq).then(|| targets.iter().map(|target| target.rect).collect())
        })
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

/// 读取指针所在窗口的控件链：由深到浅，末尾是冻结时的窗口矩形。
///
/// 只读几何信息：不取文本、不执行控件动作。桌面、非 Windows、会话过期或窗口已移位时
/// 返回空数组，由前端保留窗口/显示器兜底。
#[tauri::command]
pub async fn get_component_chain(
    app: AppHandle,
    seq: u64,
    x: i64,
    y: i64,
) -> Result<Vec<Rect>, String> {
    Ok(component_pick::query_at(&app, seq, x, y).await)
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

/// 某个遮罩的前端把内容刷成全透明后回报。
///
/// 必须收齐本轮每个遮罩的确认才认为屏上无旧帧：只改 DOM 不等于桌面已合成，
/// 任一屏没确认就保留 stale，下一轮继续走隐藏 + 沉降，宁慢不脏。
#[tauri::command]
pub fn overlay_blanked(app: AppHandle, seq: u64, label: String) -> Result<(), String> {
    if CAPTURE_SEQ.load(std::sync::atomic::Ordering::SeqCst) != seq {
        return Ok(());
    }
    let Some(state) = app.try_state::<AppState>() else {
        return Ok(());
    };
    let all_blank = state
        .overlay_blank_barrier
        .lock()
        .map(|mut barrier| barrier.mark_ready(seq, &label).is_some())
        .unwrap_or(false);
    if all_blank {
        state
            .overlays_stale
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
    Ok(())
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

    // pin 必须先收起遮罩并把焦点还给原窗口，再建贴图窗口：顺序反过来的话，
    // 交还焦点会把刚建好的贴图窗口踢到后台。
    // copy / save 不提前收：它们可能失败（剪贴板被占用、磁盘满），提前收会把选区一起丢掉，
    // 用户连重试的机会都没有。
    let hide_first = action == "pin";
    if hide_first {
        hide_overlays(&app)?;
    }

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
            .map_err(|e| format!("创建贴图任务异常：{e}"))?
            .map_err(|e| format!("创建贴图窗口失败，需要重新截图：{e}"))?;
        }
        _ => {}
    }

    if !hide_first {
        hide_overlays(&app)?;
    }

    Ok(())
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
