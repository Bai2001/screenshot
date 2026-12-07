use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Theme, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_store::StoreExt;

pub const STORE_PATH: &str = "settings.json";
pub const SETTINGS_LABEL: &str = "settings";
pub const DEFAULT_THEME: &str = "system";

pub fn normalize_theme(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" => "light",
        "dark" => "dark",
        _ => DEFAULT_THEME,
    }
}

pub fn tauri_theme(theme: &str) -> Option<Theme> {
    match normalize_theme(theme) {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

fn default_capture() -> String {
    "F1".to_string()
}

fn default_copy() -> String {
    "Ctrl+C".to_string()
}

fn default_save() -> String {
    "Ctrl+S".to_string()
}

fn default_pin() -> String {
    "Ctrl+T".to_string()
}

fn default_ocr_copy() -> String {
    "Shift+C".to_string()
}

fn default_undo() -> String {
    "Ctrl+Z".to_string()
}

fn default_redo() -> String {
    "Ctrl+Y".to_string()
}

fn default_cancel() -> String {
    "Esc".to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hotkeys {
    #[serde(default = "default_capture")]
    pub capture: String,
    #[serde(default = "default_copy")]
    pub copy: String,
    #[serde(default = "default_save")]
    pub save: String,
    #[serde(default = "default_pin")]
    pub pin: String,
    #[serde(default = "default_ocr_copy")]
    pub ocr_copy: String,
    #[serde(default = "default_undo")]
    pub undo: String,
    #[serde(default = "default_redo")]
    pub redo: String,
    #[serde(default = "default_cancel")]
    pub cancel: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            capture: default_capture(),
            copy: default_copy(),
            save: default_save(),
            pin: default_pin(),
            ocr_copy: default_ocr_copy(),
            undo: default_undo(),
            redo: default_redo(),
            cancel: default_cancel(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranslateConfig {
    pub backend: String,
    pub target: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            backend: "google".to_string(),
            target: "zh-CN".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
        }
    }
}

fn default_auto_check() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateConfig {
    #[serde(default = "default_auto_check")]
    pub auto_check: bool,
    #[serde(default)]
    pub last_checked_at: Option<u64>,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_check: default_auto_check(),
            last_checked_at: None,
        }
    }
}

/// 首次启动补默认值，与前端 plugin-store 共用同一份 settings.json。
pub fn ensure_defaults(app: &AppHandle) -> Result<(), String> {
    let store = app
        .store(STORE_PATH)
        .map_err(|e| format!("打开设置存储失败：{e}"))?;
    let mut changed = false;
    match store.get("hotkeys") {
        None => {
            store.set(
                "hotkeys",
                serde_json::to_value(Hotkeys::default()).map_err(|e| e.to_string())?,
            );
            changed = true;
        }
        Some(existing) => {
            let parsed = serde_json::from_value::<Hotkeys>(existing.clone()).unwrap_or_default();
            let completed = serde_json::to_value(&parsed).map_err(|e| e.to_string())?;
            if completed != existing {
                store.set("hotkeys", completed);
                changed = true;
            }
        }
    }
    if store.get("translate").is_none() {
        store.set(
            "translate",
            serde_json::to_value(TranslateConfig::default()).map_err(|e| e.to_string())?,
        );
        changed = true;
    }
    if store.get("theme").is_none() {
        store.set("theme", serde_json::json!(DEFAULT_THEME));
        changed = true;
    }
    match store.get("update") {
        None => {
            store.set(
                "update",
                serde_json::to_value(UpdateConfig::default()).map_err(|e| e.to_string())?,
            );
            changed = true;
        }
        Some(existing) => {
            let parsed =
                serde_json::from_value::<UpdateConfig>(existing.clone()).unwrap_or_default();
            let completed = serde_json::to_value(&parsed).map_err(|e| e.to_string())?;
            if completed != existing {
                store.set("update", completed);
                changed = true;
            }
        }
    }
    if changed {
        store.save().map_err(|e| format!("保存设置失败：{e}"))?;
    }
    Ok(())
}

pub fn read_theme(app: &AppHandle) -> String {
    let Ok(store) = app.store(STORE_PATH) else {
        return DEFAULT_THEME.to_string();
    };
    store
        .get("theme")
        .and_then(|value| value.as_str().map(normalize_theme))
        .unwrap_or(DEFAULT_THEME)
        .to_string()
}

pub fn write_theme(app: &AppHandle, theme: &str) -> Result<String, String> {
    let normalized = normalize_theme(theme).to_string();
    let store = app
        .store(STORE_PATH)
        .map_err(|e| format!("打开设置存储失败：{e}"))?;
    store.set("theme", serde_json::json!(&normalized));
    store.save().map_err(|e| format!("保存设置失败：{e}"))?;
    Ok(normalized)
}

/// 生成写入 Windows 启动注册表的命令行（去掉扩展路径前缀并用双引号包裹）。
pub fn format_run_command(exe_path: &std::path::Path) -> String {
    let text = exe_path.to_string_lossy();
    let cleaned = text.strip_prefix(r"\\?\").unwrap_or(&text);
    format!("\"{cleaned}\"")
}

#[cfg(windows)]
mod win_autostart {
    use core::ffi::c_void;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    type HKEY = *mut c_void;

    const HKEY_CURRENT_USER: HKEY = 0x8000_0001usize as HKEY;
    const KEY_READ: u32 = 0x20019;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const REG_OPTION_NON_VOLATILE: u32 = 0;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "SnapPin";

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: HKEY,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut HKEY,
        ) -> i32;
        fn RegCreateKeyExW(
            hkey: HKEY,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const c_void,
            phk_result: *mut HKEY,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: HKEY,
            lp_value_name: *const u16,
            lp_reserved: *const u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: HKEY,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: HKEY, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: HKEY) -> i32;
    }

    struct RegKey(HKEY);

    impl Drop for RegKey {
        fn drop(&mut self) {
            // SAFETY: `self.0` 由 `RegOpenKeyExW` / `RegCreateKeyExW` 成功返回，析构时只关闭一次。
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn to_wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain(Some(0)).collect()
    }

    pub fn is_enabled() -> Result<bool, String> {
        let sub_key = to_wide(RUN_KEY);
        let value_name = to_wide(VALUE_NAME);
        let mut hkey: HKEY = core::ptr::null_mut();
        // SAFETY: 传入静态非空 NUL 结尾 UTF-16 字符串与有效输出指针。
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub_key.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(format!("读取开机启动项失败（错误码 {status}）"));
        }
        let _guard = RegKey(hkey);

        let mut value_type: u32 = 0;
        let mut bytes_len: u32 = 0;
        // SAFETY: `lp_data` 传空仅探测类型与字节长度，不写入缓冲区。
        let q_status = unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                core::ptr::null(),
                &mut value_type,
                core::ptr::null_mut(),
                &mut bytes_len,
            )
        };
        if q_status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if q_status != ERROR_SUCCESS {
            return Err(format!("查询开机启动状态失败（错误码 {q_status}）"));
        }
        Ok(value_type == REG_SZ && bytes_len > 2)
    }

    pub fn set_enabled(enabled: bool, exe_path: &Path) -> Result<(), String> {
        let sub_key = to_wide(RUN_KEY);
        let value_name = to_wide(VALUE_NAME);
        if enabled {
            let mut hkey: HKEY = core::ptr::null_mut();
            // SAFETY: 创建或打开 `HKCU\...\Run` 键，成功返回的句柄由 `RegKey` RAII 释放。
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    sub_key.as_ptr(),
                    0,
                    core::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    core::ptr::null(),
                    &mut hkey,
                    core::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                return Err(format!("打开开机启动项失败（错误码 {status}）"));
            }
            let _guard = RegKey(hkey);

            let cmd = to_wide(&super::format_run_command(exe_path));
            let byte_len = u32::try_from(cmd.len() * 2).map_err(|_| "路径过长".to_string())?;
            // SAFETY: `cmd` 包含结尾 NUL 的 UTF-16LE 序列，长度精确为 `byte_len` 字节。
            let set_status = unsafe {
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr() as *const u8,
                    byte_len,
                )
            };
            if set_status != ERROR_SUCCESS {
                return Err(format!("写入开机启动项失败（错误码 {set_status}）"));
            }
            Ok(())
        } else {
            let mut hkey: HKEY = core::ptr::null_mut();
            // SAFETY: 打开 `HKCU\...\Run` 键以便删除自启动值。
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    sub_key.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if status != ERROR_SUCCESS {
                return Err(format!("打开开机启动项失败（错误码 {status}）"));
            }
            let _guard = RegKey(hkey);

            // SAFETY: 删除 `SnapPin` 值，不存在时视作已关闭。
            let del_status = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
            if del_status == ERROR_SUCCESS || del_status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("关闭开机启动项失败（错误码 {del_status}）"))
            }
        }
    }
}

pub fn is_autostart_enabled() -> Result<bool, String> {
    #[cfg(windows)]
    {
        win_autostart::is_enabled()
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

pub fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败：{e}"))?;
        win_autostart::set_enabled(enabled, &exe)?;
        Ok(enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("当前系统暂不支持开机自启动设置".to_string())
    }
}

pub fn read_hotkeys(app: &AppHandle) -> Hotkeys {
    let Ok(store) = app.store(STORE_PATH) else {
        return Hotkeys::default();
    };
    store
        .get("hotkeys")
        .and_then(|value| serde_json::from_value::<Hotkeys>(value).ok())
        .unwrap_or_default()
}

pub fn write_hotkeys(app: &AppHandle, hotkeys: &Hotkeys) -> Result<(), String> {
    let store = app
        .store(STORE_PATH)
        .map_err(|e| format!("打开设置存储失败：{e}"))?;
    store.set(
        "hotkeys",
        serde_json::to_value(hotkeys).map_err(|e| e.to_string())?,
    );
    store.save().map_err(|e| format!("保存设置失败：{e}"))
}

pub fn read_translate(app: &AppHandle) -> TranslateConfig {
    let Ok(store) = app.store(STORE_PATH) else {
        return TranslateConfig::default();
    };
    store
        .get("translate")
        .and_then(|value| serde_json::from_value::<TranslateConfig>(value).ok())
        .unwrap_or_default()
}

pub fn read_update_config(app: &AppHandle) -> UpdateConfig {
    let Ok(store) = app.store(STORE_PATH) else {
        return UpdateConfig::default();
    };
    store
        .get("update")
        .and_then(|value| serde_json::from_value::<UpdateConfig>(value).ok())
        .unwrap_or_default()
}

pub fn write_update_config(app: &AppHandle, config: &UpdateConfig) -> Result<(), String> {
    let store = app
        .store(STORE_PATH)
        .map_err(|e| format!("打开设置存储失败：{e}"))?;
    store.set(
        "update",
        serde_json::to_value(config).map_err(|e| e.to_string())?,
    );
    store.save().map_err(|e| format!("保存设置失败：{e}"))
}

pub fn write_auto_check(app: &AppHandle, enabled: bool) -> Result<UpdateConfig, String> {
    let mut config = read_update_config(app);
    config.auto_check = enabled;
    write_update_config(app, &config)?;
    Ok(config)
}

pub fn write_last_checked_at(app: &AppHandle, epoch_secs: u64) -> Result<UpdateConfig, String> {
    let mut config = read_update_config(app);
    config.last_checked_at = Some(epoch_secs);
    write_update_config(app, &config)?;
    Ok(config)
}

static BUILDING_SETTINGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct BuildingSettingsGuard;

impl Drop for BuildingSettingsGuard {
    fn drop(&mut self) {
        BUILDING_SETTINGS.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 打开或聚焦设置窗口。
///
/// 托盘菜单、单实例回调等入口都跑在主线程上，而 `WebviewWindowBuilder::build()`
/// 建窗时需要主线程继续处理消息，直接调用会自锁卡死整个应用，因此丢到后台线程。
pub fn open_settings_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(SETTINGS_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    if BUILDING_SETTINGS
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
    std::thread::spawn(move || {
        let _guard = BuildingSettingsGuard;
        if let Err(err) = build_settings_window(&handle) {
            eprintln!("打开设置窗口失败：{err}");
        }
    });
    Ok(())
}

fn build_settings_window(app: &AppHandle) -> Result<(), String> {
    WebviewWindowBuilder::new(app, SETTINGS_LABEL, WebviewUrl::App("index.html".into()))
        .title("SnapPin 设置")
        .theme(tauri_theme(&read_theme(app)))
        .additional_browser_args(crate::BROWSER_ARGS)
        .inner_size(700.0, 520.0)
        .min_inner_size(580.0, 440.0)
        .center()
        .build()
        .map_err(|e| format!("打开设置窗口失败：{e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_theme_handles_valid_and_unknown_values() {
        assert_eq!(normalize_theme("light"), "light");
        assert_eq!(normalize_theme(" DARK "), "dark");
        assert_eq!(normalize_theme("system"), "system");
        assert_eq!(normalize_theme("invalid"), "system");
        assert!(tauri_theme("system").is_none());
        assert_eq!(tauri_theme("light"), Some(Theme::Light));
        assert_eq!(tauri_theme("dark"), Some(Theme::Dark));
    }

    #[test]
    fn format_run_command_quotes_and_strips_verbatim_prefix() {
        assert_eq!(
            format_run_command(std::path::Path::new(
                r"\\?\C:\Program Files\SnapPin\SnapPin.exe"
            )),
            r#""C:\Program Files\SnapPin\SnapPin.exe""#
        );
        assert_eq!(
            format_run_command(std::path::Path::new(r"D:\工具\截图\SnapPin.exe")),
            r#""D:\工具\截图\SnapPin.exe""#
        );
    }

    #[test]
    fn hotkeys_deserializes_legacy_capture_only_json() {
        let legacy = serde_json::json!({ "capture": "Alt+F1" });
        let parsed: Hotkeys = serde_json::from_value(legacy).expect("legacy hotkeys");
        assert_eq!(parsed.capture, "Alt+F1");
        assert_eq!(parsed.copy, "Ctrl+C");
        assert_eq!(parsed.save, "Ctrl+S");
        assert_eq!(parsed.pin, "Ctrl+T");
        assert_eq!(parsed.ocr_copy, "Shift+C");
        assert_eq!(parsed.undo, "Ctrl+Z");
        assert_eq!(parsed.redo, "Ctrl+Y");
        assert_eq!(parsed.cancel, "Esc");
    }

    #[test]
    fn update_config_defaults_and_preserves_explicit_values() {
        let empty = serde_json::json!({});
        let parsed: UpdateConfig = serde_json::from_value(empty).expect("empty update config");
        assert!(parsed.auto_check);
        assert_eq!(parsed.last_checked_at, None);

        let custom = serde_json::json!({
            "autoCheck": false,
            "lastCheckedAt": 1_700_000_000u64
        });
        let parsed_custom: UpdateConfig =
            serde_json::from_value(custom).expect("custom update config");
        assert!(!parsed_custom.auto_check);
        assert_eq!(parsed_custom.last_checked_at, Some(1_700_000_000));
    }
}
