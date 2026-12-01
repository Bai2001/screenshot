use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::settings::{self, TranslateConfig};
use crate::state::AppState;

pub const TRANSLATE_LABEL: &str = "translate";
const DEFAULT_POPUP_LOGICAL_W: f64 = 420.0;
const DEFAULT_POPUP_LOGICAL_H: f64 = 320.0;
const POPUP_GAP_LOGICAL: f64 = 10.0;

static BUILDING_TRANSLATE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

struct BuildingTranslateGuard;

impl Drop for BuildingTranslateGuard {
    fn drop(&mut self) {
        BUILDING_TRANSLATE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        // Google 的免费端点对没有 User-Agent 的请求直接返回 429，必须伪装成浏览器。
        .user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
        )
        .build()
        .unwrap_or_default()
});

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TranslateResult {
    pub translated: String,
    pub source_lang: Option<String>,
    pub backend: String,
}

/// 解析 Google 免费接口响应：译文为 result[0][i][0] 拼接，源语言为 result[2]。
pub fn parse_google(value: &Value) -> Result<(String, Option<String>), String> {
    let segments = value
        .get(0)
        .and_then(Value::as_array)
        .ok_or_else(|| "Google 翻译返回格式异常：缺少译文段".to_string())?;
    let mut translated = String::new();
    for segment in segments {
        if let Some(text) = segment.get(0).and_then(Value::as_str) {
            translated.push_str(text);
        }
    }
    if translated.is_empty() {
        return Err("Google 翻译未返回译文".to_string());
    }
    let source = value
        .get(2)
        .and_then(Value::as_str)
        .map(|lang| lang.to_string());
    Ok((translated, source))
}

/// 解析 OpenAI 兼容响应：choices[0].message.content。
pub fn parse_openai(value: &Value) -> Result<String, String> {
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.to_string())
        .ok_or_else(|| "OpenAI 兼容接口未返回译文".to_string())
}

fn language_label(target: &str) -> String {
    match target {
        "zh-CN" => "简体中文",
        "en" => "英语",
        "ja" => "日语",
        "ko" => "韩语",
        "fr" => "法语",
        "de" => "德语",
        "ru" => "俄语",
        other => other,
    }
    .to_string()
}

fn truncate(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for ch in text.chars().take(limit) {
        out.push(ch);
    }
    if out.chars().count() < text.chars().count() {
        out.push('…');
    }
    out
}

fn form_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push('+'),
            b => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
    }
    out
}

async fn translate_google(text: &str, config: &TranslateConfig) -> Result<TranslateResult, String> {
    let encoded_body = format!("q={}", form_encode(text));
    // 主端点被限流（HTTP 429）时换 Google 词典端点再试一次。
    // 使用 POST 表单提交 q，避免长文本触发 GET URL 长度上限（HTTP 400/414）。
    let primary = CLIENT
        .post("https://translate.googleapis.com/translate_a/single")
        .query(&[
            ("client", "gtx"),
            ("sl", "auto"),
            ("tl", config.target.as_str()),
            ("dt", "t"),
        ])
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .body(encoded_body.clone())
        .send()
        .await;
    if let Ok(response) = primary {
        let status = response.status();
        if status.is_success() {
            let body: Value = response
                .json()
                .await
                .map_err(|e| format!("解析 Google 翻译响应失败：{e}"))?;
            let (translated, source_lang) = parse_google(&body)?;
            return Ok(TranslateResult {
                translated,
                source_lang,
                backend: "google".to_string(),
            });
        }
    }

    let response = CLIENT
        .post("https://clients5.google.com/translate_a/t")
        .query(&[
            ("client", "dict-chrome-ex"),
            ("sl", "auto"),
            ("tl", config.target.as_str()),
        ])
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .body(encoded_body)
        .send()
        .await
        .map_err(|e| format!("请求 Google 翻译失败：{e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "Google 翻译暂不可用（HTTP {status}），请稍后重试或改用 OpenAI 兼容接口"
        ));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("解析 Google 翻译响应失败：{e}"))?;
    let (translated, source_lang) = parse_google_dict(&body)?;
    Ok(TranslateResult {
        translated,
        source_lang,
        backend: "google".to_string(),
    })
}

async fn translate_openai(text: &str, config: &TranslateConfig) -> Result<TranslateResult, String> {
    if config.base_url.trim().is_empty()
        || config.api_key.trim().is_empty()
        || config.model.trim().is_empty()
    {
        return Err("请先在设置中补全 OpenAI 兼容接口配置".to_string());
    }
    let url = format!(
        "{}/chat/completions",
        config.base_url.trim().trim_end_matches('/')
    );
    let system = format!(
        "你是翻译引擎。把用户文本翻译为{}，只输出译文，不要解释。",
        language_label(&config.target)
    );
    let body = serde_json::json!({
        "model": config.model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": text },
        ],
    });
    let response = CLIENT
        .post(&url)
        .bearer_auth(&config.api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求翻译接口失败：{e}"))?;
    let status = response.status();
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        return Err(format!(
            "翻译接口返回 HTTP {status}：{}",
            truncate(&detail, 300)
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|e| format!("解析翻译接口响应失败：{e}"))?;
    Ok(TranslateResult {
        translated: parse_openai(&value)?,
        source_lang: None,
        backend: "openai".to_string(),
    })
}

/// 解析 Google 词典端点（clients5 dict-chrome-ex）的响应：`[["译文","en"], ...]`。
pub fn parse_google_dict(value: &Value) -> Result<(String, Option<String>), String> {
    let items = value
        .as_array()
        .ok_or_else(|| "Google 翻译响应格式异常".to_string())?;
    let mut text = String::new();
    let mut source = None;
    for item in items {
        let parts = item
            .as_array()
            .ok_or_else(|| "Google 翻译响应格式异常".to_string())?;
        if let Some(seg) = parts.first().and_then(Value::as_str) {
            text.push_str(seg);
        }
        if source.is_none() {
            source = parts.get(1).and_then(Value::as_str).map(str::to_string);
        }
    }
    if text.is_empty() {
        return Err("Google 翻译返回空结果".to_string());
    }
    Ok((text, source))
}

#[tauri::command]
pub async fn translate_text(app: AppHandle, text: String) -> Result<TranslateResult, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("没有可翻译的文本".to_string());
    }
    let config = settings::read_translate(&app);
    match config.backend.as_str() {
        "openai" => translate_openai(&text, &config).await,
        _ => translate_google(&text, &config).await,
    }
}

/// 在不遮挡锚点贴图的前提下，计算翻译弹窗贴近贴图且不出屏的物理像素位置。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_popup_position(
    anchor_x: i32,
    anchor_y: i32,
    anchor_w: i32,
    anchor_h: i32,
    popup_w: i32,
    popup_h: i32,
    mon_x: i32,
    mon_y: i32,
    mon_w: i32,
    mon_h: i32,
    gap: i32,
) -> (i32, i32) {
    let mon_right = mon_x + mon_w;
    let mon_bottom = mon_y + mon_h;
    let max_x = (mon_right - popup_w).max(mon_x);
    let max_y = (mon_bottom - popup_h).max(mon_y);
    let clamp_x = |x: i32| x.clamp(mon_x, max_x);
    let clamp_y = |y: i32| y.clamp(mon_y, max_y);

    let below_y = anchor_y + anchor_h + gap;
    if below_y + popup_h <= mon_bottom {
        return (clamp_x(anchor_x), below_y);
    }
    let above_y = anchor_y - gap - popup_h;
    if above_y >= mon_y {
        return (clamp_x(anchor_x), above_y);
    }
    let right_x = anchor_x + anchor_w + gap;
    if right_x + popup_w <= mon_right {
        return (right_x, clamp_y(anchor_y));
    }
    let left_x = anchor_x - gap - popup_w;
    if left_x >= mon_x {
        return (left_x, clamp_y(anchor_y));
    }
    (clamp_x(anchor_x + gap), clamp_y(anchor_y + gap))
}

fn monitor_bounds_at(x: i32, y: i32) -> (i32, i32, i32, i32, f32) {
    match xcap::Monitor::from_point(x, y) {
        Ok(monitor) => {
            let mx = monitor.x().unwrap_or(0);
            let my = monitor.y().unwrap_or(0);
            let mw = monitor.width().unwrap_or(1920) as i32;
            let mh = monitor.height().unwrap_or(1080) as i32;
            let scale = monitor.scale_factor().unwrap_or(1.0);
            (mx, my, mw, mh, if scale > 0.0 { scale } else { 1.0 })
        }
        Err(_) => (0, 0, 1920, 1080, 1.0),
    }
}

fn resolve_popup_position(app: &AppHandle, anchor_label: &str) -> (i32, i32) {
    let existing_size = app
        .get_webview_window(TRANSLATE_LABEL)
        .and_then(|w| w.outer_size().ok())
        .map(|s| (s.width as i32, s.height as i32));

    if let Some(anchor) = app.get_webview_window(anchor_label) {
        if let (Ok(pos), Ok(size)) = (anchor.outer_position(), anchor.outer_size()) {
            let cx = pos.x + (size.width as i32) / 2;
            let cy = pos.y + (size.height as i32) / 2;
            let (mx, my, mw, mh, mon_scale) = monitor_bounds_at(cx, cy);
            let scale = anchor
                .scale_factor()
                .ok()
                .filter(|s| *s > 0.0)
                .unwrap_or(f64::from(mon_scale));
            let (pw, ph) = existing_size.unwrap_or_else(|| {
                (
                    (DEFAULT_POPUP_LOGICAL_W * scale).round() as i32,
                    (DEFAULT_POPUP_LOGICAL_H * scale).round() as i32,
                )
            });
            let gap = (POPUP_GAP_LOGICAL * scale).round() as i32;
            return compute_popup_position(
                pos.x,
                pos.y,
                size.width as i32,
                size.height as i32,
                pw,
                ph,
                mx,
                my,
                mw,
                mh,
                gap,
            );
        }
    }

    let cursor = app
        .cursor_position()
        .unwrap_or(PhysicalPosition::new(200.0, 200.0));
    let (mx, my, mw, mh, mon_scale) = monitor_bounds_at(cursor.x as i32, cursor.y as i32);
    let scale = f64::from(mon_scale);
    let (pw, ph) = existing_size.unwrap_or_else(|| {
        (
            (DEFAULT_POPUP_LOGICAL_W * scale).round() as i32,
            (DEFAULT_POPUP_LOGICAL_H * scale).round() as i32,
        )
    });
    let x = (cursor.x as i32 + 16).clamp(mx, (mx + mw - pw).max(mx));
    let y = (cursor.y as i32 + 16).clamp(my, (my + mh - ph).max(my));
    (x, y)
}

#[tauri::command]
pub fn get_translate_popup(app: AppHandle) -> Result<Option<TranslateResult>, String> {
    let state = app.state::<AppState>();
    let popup = state
        .translate_popup
        .lock()
        .map_err(|_| "翻译弹窗状态锁被污染".to_string())?;
    Ok(popup.clone())
}

#[tauri::command]
pub async fn open_translate_window(
    app: AppHandle,
    anchor_label: String,
    result: TranslateResult,
) -> Result<(), String> {
    {
        let state = app.state::<AppState>();
        let mut popup = state
            .translate_popup
            .lock()
            .map_err(|_| "翻译弹窗状态锁被污染".to_string())?;
        *popup = Some(result.clone());
    }

    let (x, y) = resolve_popup_position(&app, &anchor_label);

    if let Some(window) = app.get_webview_window(TRANSLATE_LABEL) {
        let _ = window.unminimize();
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = app.emit_to(
            tauri::EventTarget::webview_window(TRANSLATE_LABEL),
            "translate-popup-update",
            &result,
        );
        window
            .show()
            .map_err(|e| format!("显示翻译窗口失败：{e}"))?;
        let _ = window.set_always_on_top(true);
        let _ = window.set_focus();
        return Ok(());
    }

    if BUILDING_TRANSLATE
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return Ok(());
    }

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = BuildingTranslateGuard;
        if let Some(window) = handle.get_webview_window(TRANSLATE_LABEL) {
            let _ = window.set_position(PhysicalPosition::new(x, y));
            let _ = window.show();
            let _ = window.set_always_on_top(true);
            let _ = window.set_focus();
            return Ok(());
        }
        let window = WebviewWindowBuilder::new(
            &handle,
            TRANSLATE_LABEL,
            WebviewUrl::App("index.html".into()),
        )
        .title("SnapPin 翻译")
        .additional_browser_args(crate::BROWSER_ARGS)
        .inner_size(DEFAULT_POPUP_LOGICAL_W, DEFAULT_POPUP_LOGICAL_H)
        .min_inner_size(280.0, 180.0)
        .decorations(false)
        .resizable(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(true)
        .visible(false)
        .build()
        .map_err(|e| format!("打开翻译窗口失败：{e}"))?;
        let _ = window.set_position(PhysicalPosition::new(x, y));
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("打开翻译窗口任务异常：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_google_real_fixture() {
        let value = json!([
            [["你好世界", "hello world", null, null, 10.0]],
            null,
            "en",
            null,
            null,
            null,
            0.76,
            [],
            [["en"], null, [0.76], ["en"]]
        ]);
        let (text, source) = parse_google(&value).unwrap();
        assert_eq!(text, "你好世界");
        assert_eq!(source.as_deref(), Some("en"));
    }

    #[test]
    fn parse_google_dict_fixture() {
        let value = json!([["你好世界", "en"], ["第二段", "fr"]]);
        let (text, source) = parse_google_dict(&value).unwrap();
        assert_eq!(text, "你好世界第二段");
        assert_eq!(source.as_deref(), Some("en"));
    }

    #[test]
    fn parse_google_joins_segments() {
        let value = json!([[["第一段", "a"], ["第二段", "b"]], null, "en"]);
        let (text, _) = parse_google(&value).unwrap();
        assert_eq!(text, "第一段第二段");
    }

    #[test]
    fn parse_google_rejects_bad_shape() {
        assert!(parse_google(&json!({"error": "nope"})).is_err());
        assert!(parse_google(&json!([[["", "x"]], null, "en"])).is_err());
    }

    #[test]
    fn parse_openai_content() {
        let value =
            json!({ "choices": [{ "message": { "role": "assistant", "content": " 译文 " } }] });
        assert_eq!(parse_openai(&value).unwrap(), "译文");
    }

    #[test]
    fn parse_openai_rejects_missing_fields() {
        assert!(parse_openai(&json!({ "choices": [] })).is_err());
        assert!(
            parse_openai(&json!({ "choices": [{ "message": { "content": "   " } }] })).is_err()
        );
    }

    #[test]
    fn form_encode_handles_ascii_symbols_and_cjk() {
        assert_eq!(
            form_encode("hello world&a=b+c%1\n中文"),
            "hello+world%26a%3Db%2Bc%251%0A%E4%B8%AD%E6%96%87"
        );
    }

    #[test]
    fn compute_popup_position_avoids_screen_edges() {
        // 下方空间充足：放到贴图正下方，向右夹紧到显示器内
        assert_eq!(
            compute_popup_position(1600, 100, 300, 150, 420, 320, 0, 0, 1920, 1080, 10),
            (1500, 260)
        );
        // 靠屏幕底部：翻转放到贴图上方
        assert_eq!(
            compute_popup_position(200, 820, 300, 180, 420, 320, 0, 0, 1920, 1080, 10),
            (200, 490)
        );
        // 超高贴图上下都放不下：右侧放得下时放到右侧
        assert_eq!(
            compute_popup_position(100, 100, 300, 900, 420, 320, 0, 0, 1920, 1080, 10),
            (410, 100)
        );
        // 右侧也放不下：放到左侧
        assert_eq!(
            compute_popup_position(1450, 100, 400, 900, 420, 320, 0, 0, 1920, 1080, 10),
            (1020, 100)
        );
    }
}
