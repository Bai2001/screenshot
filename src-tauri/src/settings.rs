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

const TASK_NAME: &str = "SnapPin";

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 去掉 `\\?\` 扩展路径前缀。
fn clean_exe_path(exe_path: &std::path::Path) -> String {
    let text = exe_path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// 生成「登录时以最高权限运行」的计划任务 XML。
///
/// 程序清单要求管理员权限（见 build.rs），写在注册表 Run 键里会被系统在登录时直接跳过；
/// 计划任务的 HighestAvailable 可以在登录时免 UAC 提权启动。
/// 同时关闭电池限制与执行时限，避免默认设置让任务在笔记本上不启动或被中途终止。
pub fn build_task_xml(exe_path: &std::path::Path, user: &str) -> String {
    let exe = clean_exe_path(exe_path);
    let dir = std::path::Path::new(&exe)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let exe = xml_escape(&exe);
    let dir = xml_escape(&dir);
    let user = xml_escape(user);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>SnapPin 开机自启动</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{exe}</Command><WorkingDirectory>{dir}</WorkingDirectory></Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(windows)]
mod win_autostart {
    use core::ffi::c_void;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Output};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // ---- 计划任务（当前实现）----

    fn schtasks(args: &[&str]) -> Result<Output, String> {
        Command::new("schtasks")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("调用 schtasks 失败：{e}"))
    }

    pub fn is_enabled() -> Result<bool, String> {
        Ok(schtasks(&["/Query", "/TN", super::TASK_NAME])?
            .status
            .success())
    }

    fn current_user() -> Result<String, String> {
        let name = std::env::var("USERNAME").map_err(|_| "无法获取当前用户名".to_string())?;
        Ok(match std::env::var("USERDOMAIN") {
            Ok(domain) if !domain.is_empty() => format!("{domain}\\{name}"),
            _ => name,
        })
    }

    pub fn set_enabled(enabled: bool, exe_path: &Path) -> Result<(), String> {
        if enabled {
            let xml = super::build_task_xml(exe_path, &current_user()?);
            // schtasks 的 /XML 要求 UTF-16LE（带 BOM）文件。
            let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
            for unit in xml.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            let file = std::env::temp_dir().join("snappin-autostart-task.xml");
            std::fs::write(&file, bytes).map_err(|e| format!("写入任务定义失败：{e}"))?;
            let result = schtasks(&[
                "/Create",
                "/TN",
                super::TASK_NAME,
                "/XML",
                &file.to_string_lossy(),
                "/F",
            ]);
            let _ = std::fs::remove_file(&file);
            let output = result?;
            if !output.status.success() {
                return Err(format!(
                    "创建开机启动任务失败：{}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        } else if is_enabled()? {
            let output = schtasks(&["/Delete", "/TN", super::TASK_NAME, "/F"])?;
            if !output.status.success() {
                return Err(format!(
                    "删除开机启动任务失败：{}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        Ok(())
    }

    // ---- 旧版注册表 Run 键（仅用于迁移清理）----

    type HKEY = *mut c_void;

    const HKEY_CURRENT_USER: HKEY = 0x8000_0001usize as HKEY;
    const KEY_SET_VALUE: u32 = 0x0002;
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
        fn RegDeleteValueW(hkey: HKEY, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: HKEY) -> i32;
    }

    fn to_wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain(Some(0)).collect()
    }

    /// 删除旧版本写入的 `HKCU\...\Run\SnapPin`；不存在视作成功。返回是否真的删除了旧值。
    pub fn remove_legacy_run_value() -> Result<bool, String> {
        let sub_key = to_wide(RUN_KEY);
        let value_name = to_wide(VALUE_NAME);
        let mut hkey: HKEY = core::ptr::null_mut();
        // SAFETY: 传入静态非空 NUL 结尾 UTF-16 字符串与有效输出指针。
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
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(format!("打开旧开机启动项失败（错误码 {status}）"));
        }
        // SAFETY: `hkey` 由上面成功的 `RegOpenKeyExW` 返回，删除后关闭一次。
        let del_status = unsafe { RegDeleteValueW(hkey, value_name.as_ptr()) };
        // SAFETY: 同上，仅关闭一次。
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        match del_status {
            ERROR_SUCCESS => Ok(true),
            ERROR_FILE_NOT_FOUND => Ok(false),
            other => Err(format!("清理旧开机启动项失败（错误码 {other}）")),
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
        // 无论开关方向，旧版 Run 键都不再需要。
        let _ = win_autostart::remove_legacy_run_value();
        Ok(enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("当前系统暂不支持开机自启动设置".to_string())
    }
}

/// 启动时调用：把旧版注册表自启迁移为计划任务，并刷新任务里记录的程序路径
/// （程序被移动或重装到新目录后，旧路径会让自启静默失效）。
pub fn migrate_and_refresh_autostart() {
    #[cfg(windows)]
    {
        let had_legacy = win_autostart::remove_legacy_run_value().unwrap_or_else(|e| {
            eprintln!("{e}");
            false
        });
        let enabled = win_autostart::is_enabled().unwrap_or(false);
        if had_legacy || enabled {
            if let Err(err) = set_autostart_enabled(true) {
                eprintln!("刷新开机自启动失败：{err}");
            }
        }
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
    fn build_task_xml_strips_prefix_escapes_and_runs_highest() {
        let xml = build_task_xml(
            std::path::Path::new(r"\\?\C:\Program Files\Snap&Pin\SnapPin.exe"),
            r"PC\用户",
        );
        assert!(xml.contains(r"<Command>C:\Program Files\Snap&amp;Pin\SnapPin.exe</Command>"));
        assert!(
            xml.contains(r"<WorkingDirectory>C:\Program Files\Snap&amp;Pin</WorkingDirectory>")
        );
        assert!(xml.contains(r"<UserId>PC\用户</UserId>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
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
