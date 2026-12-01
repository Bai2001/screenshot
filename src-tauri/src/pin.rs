use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use uuid::Uuid;

use crate::capture::{b64, decode_png, encode_png};
use crate::clipboard;
use crate::state::{AppState, PinImage};

pub const PIN_PREFIX: &str = "pin-";
/// 贴图窗口在图片上方预留的工具栏逻辑高度（与前端 `PinView.vue` 的 `TOOLBAR_BAND` 一致）。
const TOOLBAR_BAND_LOGICAL: f64 = 38.0;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinImageData {
    pub annotated_base64: String,
    pub original_base64: String,
    pub width: u32,
    pub height: u32,
}

/// 光标所在显示器的 (x, y, width, height, scale)。
fn monitor_at_cursor(app: &AppHandle) -> (i32, i32, u32, u32, f32) {
    let cursor = app
        .cursor_position()
        .unwrap_or(PhysicalPosition::new(100.0, 100.0));
    match xcap::Monitor::from_point(cursor.x as i32, cursor.y as i32) {
        Ok(monitor) => {
            let x = monitor.x().unwrap_or(0);
            let y = monitor.y().unwrap_or(0);
            let w = monitor.width().unwrap_or(1920);
            let h = monitor.height().unwrap_or(1080);
            let scale = monitor.scale_factor().unwrap_or(1.0);
            (x, y, w, h, if scale > 0.0 { scale } else { 1.0 })
        }
        Err(_) => (
            0,
            0,
            1920,
            1080,
            app.primary_monitor()
                .ok()
                .flatten()
                .map(|monitor| monitor.scale_factor() as f32)
                .filter(|scale| *scale > 0.0)
                .unwrap_or(1.0),
        ),
    }
}

/// 创建置顶贴图窗口，返回窗口 id。
/// `position` 为 `Some` 时直接定位到指定桌面物理坐标（如截图选区原位置）；
/// 为 `None` 时跟随光标所在位置并夹紧到所在显示器。
pub fn create_pin_window(
    app: &AppHandle,
    annotated_png: Vec<u8>,
    original_png: Vec<u8>,
    width: u32,
    height: u32,
    scale: f32,
    position: Option<PhysicalPosition<i32>>,
) -> Result<String, String> {
    if width == 0 || height == 0 {
        return Err("贴图尺寸为 0".to_string());
    }
    let id = Uuid::new_v4().to_string();
    {
        let state = app.state::<AppState>();
        let mut pins = state
            .pins
            .lock()
            .map_err(|_| "贴图状态锁被污染".to_string())?;
        pins.insert(
            id.clone(),
            PinImage {
                annotated_png,
                original_png,
                width,
                height,
            },
        );
    }

    let scale = if scale > 0.0 { scale } else { 1.0 };
    // 图片上方留出工具栏带，工具条不再压住截图内容。
    let band = (TOOLBAR_BAND_LOGICAL * f64::from(scale)).round() as i32;
    let label = format!("{PIN_PREFIX}{id}");
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
        .title("SnapPin 贴图")
        .additional_browser_args(crate::BROWSER_ARGS)
        .inner_size(
            f64::from(width) / f64::from(scale),
            f64::from(height + band as u32) / f64::from(scale),
        )
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .maximizable(false)
        .minimizable(false)
        .build()
        .map_err(|e| format!("创建贴图窗口失败：{e}"))?;

    // 图片本体位于窗口顶部工具栏带之下，窗口 y 相应上移 band，使图片仍落在原桌面位置。
    let (mx, my, mw, mh, _) = monitor_at_cursor(app);
    let max_x = (mx + mw as i32 - width as i32).max(mx);
    let max_y = (my + mh as i32 - (height as i32 + band)).max(my);
    let target_pos = match position {
        Some(pos) => PhysicalPosition::new(
            pos.x.clamp(mx, max_x),
            (pos.y - band).clamp(my, max_y),
        ),
        None => {
            let cursor = app
                .cursor_position()
                .unwrap_or(PhysicalPosition::new(100.0, 100.0));
            PhysicalPosition::new(
                (cursor.x as i32 + 16).clamp(mx, max_x),
                (cursor.y as i32 + 16 - band).clamp(my, max_y),
            )
        }
    };
    // 先定位到目标显示器再设置物理尺寸，避免跨不同 DPI 屏幕移动时触发 WM_DPICHANGED 缩放。
    let _ = window.set_position(target_pos);
    let _ = window.set_size(PhysicalSize::new(width, height + band as u32));
    let _ = window.set_resizable(false);

    // 前端未及时 overlay_ready 时的兜底显示。
    let fallback = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if matches!(fallback.is_visible(), Ok(false)) {
            let _ = fallback.show();
        }
    });

    Ok(id)
}

/// 剪贴板有图则创建贴图窗口，否则无操作。
pub fn do_pin_from_clipboard(app: &AppHandle) -> Result<(), String> {
    if let Ok(image) = clipboard::get_rgba() {
        let png = encode_png(&image)?;
        let (width, height) = (image.width(), image.height());
        let (_, _, _, _, scale) = monitor_at_cursor(app);
        create_pin_window(app, png.clone(), png, width, height, scale, None)?;
    }
    Ok(())
}

/// 热键/托盘回调跑在主线程上，建窗会自锁，所以统一丢到后台线程。
pub fn pin_from_clipboard_bg(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = do_pin_from_clipboard(&handle) {
            eprintln!("贴图失败：{err}");
        }
    });
}

#[tauri::command]
pub async fn pin_from_clipboard(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || do_pin_from_clipboard(&handle))
        .await
        .map_err(|e| format!("贴图任务异常：{e}"))?
}

#[tauri::command]
pub fn get_pin_image(app: AppHandle, id: String) -> Result<PinImageData, String> {
    let state = app.state::<AppState>();
    let pins = state
        .pins
        .lock()
        .map_err(|_| "贴图状态锁被污染".to_string())?;
    let pin = pins.get(&id).ok_or_else(|| "贴图已关闭".to_string())?;
    Ok(PinImageData {
        annotated_base64: b64(&pin.annotated_png),
        original_base64: b64(&pin.original_png),
        width: pin.width,
        height: pin.height,
    })
}

#[tauri::command]
pub fn copy_pin_image(app: AppHandle, id: String) -> Result<(), String> {
    let png = {
        let state = app.state::<AppState>();
        let pins = state
            .pins
            .lock()
            .map_err(|_| "贴图状态锁被污染".to_string())?;
        let pin = pins.get(&id).ok_or_else(|| "贴图已关闭".to_string())?;
        pin.annotated_png.clone()
    };
    let image = decode_png(&png)?;
    clipboard::set_rgba(&image)
}

#[tauri::command]
pub fn save_pin_image(app: AppHandle, id: String, path: String) -> Result<(), String> {
    crate::capture::validate_png_path(&path)?;
    let png = {
        let state = app.state::<AppState>();
        let pins = state
            .pins
            .lock()
            .map_err(|_| "贴图状态锁被污染".to_string())?;
        let pin = pins.get(&id).ok_or_else(|| "贴图已关闭".to_string())?;
        pin.annotated_png.clone()
    };
    std::fs::write(&path, png).map_err(|e| format!("写入文件失败：{e}"))
}

#[tauri::command]
pub fn pin_png_base64(app: AppHandle, id: String) -> Result<String, String> {
    let state = app.state::<AppState>();
    let pins = state
        .pins
        .lock()
        .map_err(|_| "贴图状态锁被污染".to_string())?;
    let pin = pins.get(&id).ok_or_else(|| "贴图已关闭".to_string())?;
    Ok(b64(&pin.annotated_png))
}
