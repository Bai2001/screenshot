use std::sync::Mutex;
use std::time::Instant;

use oar_ocr::oarocr::{OAROCR, OAROCRBuilder};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::capture::{self, Rect};
use crate::state::AppState;

pub type OcrEngine = OAROCR;

const DET_MODEL: &str = "pp-ocrv5_mobile_det.onnx";
const REC_MODEL: &str = "pp-ocrv5_mobile_rec.onnx";
const DICT: &str = "ppocrv5_dict.txt";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OcrLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub confidence: f32,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub lines: Vec<OcrLine>,
    pub elapsed_ms: u64,
}

/// 懒加载 OCR 引擎。裸文件名会触发 ModelScope 自动下载（首次约 21MB）。
pub fn engine(state: &AppState) -> Result<&Mutex<OcrEngine>, String> {
    if let Some(engine) = state.ocr.get() {
        return Ok(engine);
    }
    let _init_guard = state
        .ocr_init
        .lock()
        .map_err(|_| "OCR 初始化锁被污染".to_string())?;
    if let Some(engine) = state.ocr.get() {
        return Ok(engine);
    }
    let built = OAROCRBuilder::new(DET_MODEL, REC_MODEL, DICT)
        .build()
        .map_err(|e| format!("OCR 引擎初始化失败：{e}"))?;
    let _ = state.ocr.set(Mutex::new(built));
    state
        .ocr
        .get()
        .ok_or_else(|| "OCR 引擎初始化失败".to_string())
}

/// 启动预热：后台先建好引擎（首次会下载模型），避免第一次 OCR 时长时间等待。
pub fn prewarm(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Err(error) = engine(&state) {
        eprintln!("OCR 引擎预热失败：{error}");
    }
}

/// 引擎是否已就绪。前端据此决定要不要提示「首次使用需下载模型」。
#[tauri::command]
pub fn ocr_ready(app: AppHandle) -> bool {
    app.state::<AppState>().ocr.get().is_some()
}

pub fn run_ocr(app: &AppHandle, png: &[u8]) -> Result<OcrResult, String> {
    let image = image::load_from_memory(png)
        .map_err(|e| format!("OCR 输入图片解码失败：{e}"))?
        .to_rgb8();
    run_ocr_image(app, image)
}

pub fn run_ocr_image(app: &AppHandle, image: image::RgbImage) -> Result<OcrResult, String> {
    let started = Instant::now();

    let state = app.state::<AppState>();
    let engine = engine(&state)?;
    let guard = engine.lock().map_err(|_| "OCR 引擎锁被污染".to_string())?;
    let pages = guard
        .predict(vec![image])
        .map_err(|e| format!("OCR 识别失败：{e}"))?;
    drop(guard);

    let mut lines: Vec<OcrLine> = Vec::new();
    for page in pages {
        for region in page.text_regions {
            let Some(text) = region.text else { continue };
            let text = text.to_string();
            if text.trim().is_empty() {
                continue;
            }
            let (x0, y0, x1, y1) = region.bounding_box.aabb();
            lines.push(OcrLine {
                text,
                x: x0,
                y: y0,
                w: (x1 - x0).max(0.0),
                h: (y1 - y0).max(0.0),
                confidence: region.confidence.unwrap_or(0.0),
            });
        }
    }

    // 阅读顺序：先上后下，再左右。
    lines.sort_by(|a, b| {
        let ay = (a.y / 8.0).round();
        let by = (b.y / 8.0).round();
        ay.partial_cmp(&by)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });

    Ok(OcrResult {
        lines,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
fn crop_rgba_to_rgb(
    raw: &[u8],
    full_w: u32,
    full_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<image::RgbImage, String> {
    let expected = (full_w as usize)
        .checked_mul(full_h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "原图尺寸溢出".to_string())?;
    if raw.len() != expected {
        return Err("冻结图数据长度异常".to_string());
    }
    if x.checked_add(w).is_none_or(|end| end > full_w)
        || y.checked_add(h).is_none_or(|end| end > full_h)
        || w == 0
        || h == 0
    {
        return Err("裁剪区域越界或为空".to_string());
    }
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    let stride = (full_w as usize) * 4;
    for row in 0..(h as usize) {
        let row_start = ((y as usize) + row) * stride + (x as usize) * 4;
        let row_end = row_start + (w as usize) * 4;
        for px in raw[row_start..row_end].chunks_exact(4) {
            rgb.extend_from_slice(&px[..3]);
        }
    }
    image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| "构造裁剪图失败".to_string())
}

/// 立即隐藏截图遮罩，在后台线程完成选区 OCR 并写入剪贴板。
#[tauri::command]
pub fn ocr_copy_region(app: AppHandle, rect: Rect) -> Result<(), String> {
    let rgba = {
        let state = app.state::<AppState>();
        let captures = state
            .captures
            .lock()
            .map_err(|_| "截图状态锁被污染".to_string())?;
        let (rgba, _) = capture::composite_desktop_rect(&captures, rect)?;
        rgba
    };

    capture::hide_overlays(&app)?;

    let handle = app.clone();
    std::thread::spawn(move || {
        let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
        let result = match run_ocr_image(&handle, rgb) {
            Ok(res) => res,
            Err(err) => {
                eprintln!("后台 OCR 识别失败：{err}");
                return;
            }
        };
        if result.lines.is_empty() {
            return;
        }
        let text: String = result
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(err) = crate::clipboard::set_text(&text) {
            eprintln!("后台 OCR 复制文本失败：{err}");
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn ocr_region(app: AppHandle, rect: Rect) -> Result<OcrResult, String> {
    let png = capture::cropped_original(&app, rect)?;
    tauri::async_runtime::spawn_blocking(move || run_ocr(&app, &png))
        .await
        .map_err(|e| format!("OCR 任务执行失败：{e}"))?
}

#[tauri::command]
pub async fn ocr_pin(app: AppHandle, id: String) -> Result<OcrResult, String> {
    let png = {
        let state = app.state::<AppState>();
        let pins = state
            .pins
            .lock()
            .map_err(|_| "贴图状态锁被污染".to_string())?;
        let pin = pins.get(&id).ok_or_else(|| "贴图已关闭".to_string())?;
        pin.original_png.clone()
    };
    tauri::async_runtime::spawn_blocking(move || run_ocr(&app, &png))
        .await
        .map_err(|e| format!("OCR 任务执行失败：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_rgba_to_rgb_extracts_subrect() {
        // 3x2 RGBA image; each pixel is [R, G, B, 255]
        let raw: Vec<u8> = vec![
            1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, // row 0
            10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18, 255, // row 1
        ];
        let cropped = crop_rgba_to_rgb(&raw, 3, 2, 1, 1, 2, 1).expect("valid crop");
        assert_eq!(cropped.width(), 2);
        assert_eq!(cropped.height(), 1);
        assert_eq!(cropped.as_raw(), &[13, 14, 15, 16, 17, 18]);

        assert!(crop_rgba_to_rgb(&raw, 3, 2, 2, 0, 2, 1).is_err());
        assert!(crop_rgba_to_rgb(&raw, 3, 2, 0, 0, 0, 1).is_err());
        assert!(crop_rgba_to_rgb(&raw[..8], 3, 2, 0, 0, 1, 1).is_err());
    }
}
