use arboard::Clipboard;
use image::RgbaImage;

/// 把 RGBA 图片写入系统剪贴板。
pub fn set_rgba(img: &RgbaImage) -> Result<(), String> {
    let mut clipboard = Clipboard::new().map_err(|e| format!("打开剪贴板失败：{e}"))?;
    clipboard
        .set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: std::borrow::Cow::Borrowed(img.as_raw()),
        })
        .map_err(|e| format!("写入剪贴板失败：{e}"))
}

/// 从系统剪贴板读取 RGBA 图片。
pub fn get_rgba() -> Result<RgbaImage, String> {
    let mut clipboard = Clipboard::new().map_err(|e| format!("打开剪贴板失败：{e}"))?;
    let data = clipboard
        .get_image()
        .map_err(|e| format!("读取剪贴板图片失败：{e}"))?;
    RgbaImage::from_raw(
        data.width as u32,
        data.height as u32,
        data.bytes.into_owned(),
    )
    .ok_or_else(|| "剪贴板图片数据尺寸与像素数量不一致".to_string())
}

/// 把纯文本写入系统剪贴板（OCR 文本复制走这里，避免依赖 WebView 的剪贴板权限）。
pub fn set_text(text: &str) -> Result<(), String> {
    let mut clipboard = Clipboard::new().map_err(|e| format!("打开剪贴板失败：{e}"))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("写入剪贴板失败：{e}"))
}
