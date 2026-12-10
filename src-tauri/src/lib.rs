mod capture;
mod clipboard;
mod ocr;
mod pin;
mod settings;
mod state;
mod translate;
mod updater;

use std::sync::atomic::Ordering;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::settings::Hotkeys;
use crate::state::AppState;

/// WebView2 启动参数。wry 会用这里覆盖环境变量 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS，
/// 默认值必须自己补上；调试构建额外开 CDP 端口，便于用 DevTools 协议排查前端。
#[cfg(debug_assertions)]
pub(crate) const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port=9222";
#[cfg(not(debug_assertions))]
pub(crate) const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// 改热键：校验并更新全局/本地快捷键；全局热键注册失败时回滚到旧值，成功则广播通知各窗口。
#[tauri::command]
fn set_hotkeys(app: AppHandle, hotkeys: Hotkeys) -> Result<Hotkeys, String> {
    let next = Hotkeys {
        capture: hotkeys.capture.trim().to_string(),
        copy: hotkeys.copy.trim().to_string(),
        save: hotkeys.save.trim().to_string(),
        pin: hotkeys.pin.trim().to_string(),
        ocr_copy: hotkeys.ocr_copy.trim().to_string(),
        undo: hotkeys.undo.trim().to_string(),
        redo: hotkeys.redo.trim().to_string(),
        cancel: hotkeys.cancel.trim().to_string(),
    };
    let required = [
        (&next.capture, "截图热键不能为空"),
        (&next.copy, "复制图片快捷键不能为空"),
        (&next.save, "保存图片快捷键不能为空"),
        (&next.pin, "贴图快捷键不能为空"),
        (&next.ocr_copy, "OCR 复制快捷键不能为空"),
        (&next.undo, "撤销快捷键不能为空"),
        (&next.redo, "重做快捷键不能为空"),
        (&next.cancel, "取消/关闭快捷键不能为空"),
    ];
    for (value, msg) in required {
        if value.is_empty() {
            return Err(msg.to_string());
        }
    }

    let state = app.state::<AppState>();
    let old = state
        .capture_hotkey
        .lock()
        .map_err(|_| "热键状态锁被污染".to_string())?
        .clone();

    if let Err(err) = register_hotkeys(&app, &next) {
        let rollback = Hotkeys {
            capture: old,
            ..Hotkeys::default()
        };
        if let Err(rollback_err) = register_hotkeys(&app, &rollback) {
            eprintln!("回滚热键失败：{rollback_err}");
        }
        return Err(err);
    }

    *state
        .capture_hotkey
        .lock()
        .map_err(|_| "热键状态锁被污染".to_string())? = next.capture.clone();
    settings::write_hotkeys(&app, &next)?;
    let _ = app.emit("hotkeys-updated", &next);
    Ok(next)
}

#[tauri::command]
fn set_theme(app: AppHandle, theme: String) -> Result<String, String> {
    let normalized = settings::write_theme(&app, &theme)?;
    let native_theme = settings::tauri_theme(&normalized);
    for window in app.webview_windows().values() {
        let _ = window.set_theme(native_theme);
    }
    let _ = app.emit("theme-updated", &normalized);
    Ok(normalized)
}

#[tauri::command]
fn get_autostart() -> Result<bool, String> {
    settings::is_autostart_enabled()
}

#[tauri::command]
fn set_autostart(enabled: bool) -> Result<bool, String> {
    settings::set_autostart_enabled(enabled)
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    clipboard::set_text(&text)
}

/// 立即开始区域截图（托盘、热键与调试入口共用同一实现）。
#[tauri::command]
fn start_capture(app: AppHandle) -> Result<(), String> {
    capture::start_capture(&app)
}

fn register_hotkeys(app: &AppHandle, hotkeys: &Hotkeys) -> Result<(), String> {
    let shortcuts = app.global_shortcut();
    shortcuts
        .unregister_all()
        .map_err(|e| format!("清空旧热键失败：{e}"))?;

    shortcuts
        .on_shortcut(hotkeys.capture.as_str(), |app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                if let Err(err) = capture::start_capture(app) {
                    eprintln!("截图失败：{err}");
                }
            }
        })
        .map_err(|e| format!("注册截图热键「{}」失败：{e}", hotkeys.capture))?;

    Ok(())
}

fn build_tray_menu(
    app: &AppHandle,
    available_version: Option<&str>,
) -> tauri::Result<Menu<tauri::Wry>> {
    let capture_item = MenuItem::with_id(app, "capture", "截图", true, None::<&str>)?;
    let pin_item = MenuItem::with_id(app, "pin", "贴图", true, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    if let Some(version) = available_version {
        let label = format!("发现新版本 v{}", version.trim_start_matches('v'));
        let update_item = MenuItem::with_id(app, "update", label, true, None::<&str>)?;
        let separator = PredefinedMenuItem::separator(app)?;
        Menu::with_items(
            app,
            &[
                &update_item,
                &separator,
                &capture_item,
                &pin_item,
                &settings_item,
                &quit_item,
            ],
        )
    } else {
        Menu::with_items(app, &[&capture_item, &pin_item, &settings_item, &quit_item])
    }
}

pub(crate) fn refresh_tray_menu(app: &AppHandle, available_version: Option<&str>) {
    let Some(tray) = app.tray_by_id("snappin") else {
        return;
    };
    match build_tray_menu(app, available_version) {
        Ok(menu) => {
            if let Err(err) = tray.set_menu(Some(menu)) {
                eprintln!("刷新托盘菜单失败：{err}");
            }
        }
        Err(err) => eprintln!("构建托盘菜单失败：{err}"),
    }
    let tooltip = match available_version {
        Some(version) => format!("SnapPin 截图贴图（有新版本 v{}）", version.trim_start_matches('v')),
        None => "SnapPin 截图贴图".to_string(),
    };
    if let Err(err) = tray.set_tooltip(Some(&tooltip)) {
        eprintln!("更新托盘提示失败：{err}");
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_tray_menu(app, None)?;

    let mut builder = TrayIconBuilder::with_id("snappin")
        .tooltip("SnapPin 截图贴图")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "update" => {
                if let Err(err) = settings::open_settings_window(app) {
                    eprintln!("打开设置失败：{err}");
                }
                let _ = app.emit("open-settings-tab", "general");
            }
            "capture" => {
                if let Err(err) = capture::start_capture(app) {
                    eprintln!("截图失败：{err}");
                }
            }
            "pin" => {
                pin::pin_from_clipboard_bg(app);
            }
            "settings" => {
                if let Err(err) = settings::open_settings_window(app) {
                    eprintln!("打开设置失败：{err}");
                }
            }
            "quit" => {
                app.state::<AppState>().quit.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Err(err) = capture::start_capture(tray.app_handle()) {
                    eprintln!("截图失败：{err}");
                }
            }
        });

    match app.default_window_icon() {
        Some(icon) => builder = builder.icon(icon.clone()),
        None => eprintln!("未找到默认窗口图标，托盘图标可能不可见"),
    }

    builder.build(app)?;
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Err(err) = settings::open_settings_window(app) {
                eprintln!("聚焦设置失败：{err}");
            }
        }))
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState::new(Hotkeys::default().capture))
        .manage(updater::UpdaterState::new(
            env!("CARGO_PKG_VERSION").to_string(),
        ))
        .invoke_handler(tauri::generate_handler![
            capture::get_capture_raw,
            capture::get_capture_meta,
            capture::get_component_chain,
            capture::overlay_ready,
            capture::sync_capture_selection,
            capture::cancel_capture,
            capture::overlay_blanked,
            capture::finish_capture,
            capture::write_png,
            ocr::ocr_region,
            ocr::ocr_copy_region,
            ocr::ocr_pin,
            ocr::ocr_ready,
            pin::pin_from_clipboard,
            pin::get_pin_image,
            pin::copy_pin_image,
            pin::save_pin_image,
            pin::pin_png_base64,
            translate::translate_text,
            translate::open_translate_window,
            translate::get_translate_popup,
            set_hotkeys,
            set_theme,
            get_autostart,
            set_autostart,
            copy_text,
            start_capture,
            updater::get_update_state,
            updater::set_auto_check_update,
            updater::check_update,
            updater::install_update,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            if let Err(err) = settings::ensure_defaults(&handle) {
                eprintln!("初始化设置失败：{err}");
            }

            std::thread::spawn(settings::migrate_and_refresh_autostart);

            let hotkeys = settings::read_hotkeys(&handle);
            {
                let state = handle.state::<AppState>();
                if let Ok(mut current) = state.capture_hotkey.lock() {
                    *current = hotkeys.capture.clone();
                }
            }
            if let Err(err) = register_hotkeys(&handle, &hotkeys) {
                eprintln!("{err}");
            }

            if let Err(err) = setup_tray(&handle) {
                eprintln!("创建托盘失败：{err}");
            }

            // 遮罩窗口常驻：启动后在后台建好并保持隐藏，热键时只换图 + show，
            // 否则每次都等 webview 冷启动（开发构建下 1 秒以上）才能出遮罩。
            let overlay_app = handle.clone();
            std::thread::spawn(move || {
                if let Err(err) = capture::ensure_overlays(&overlay_app) {
                    eprintln!("预建截图遮罩失败：{err}");
                }
            });

            // 空闲巡检：显示器休眠/扩展屏掉线后 Windows 会挪动遮罩窗口，若等到按热键
            // 那一刻才重建，首次截图要多付一次销毁 + 建窗 + 页面冷启动。巡检把这件事
            // 提前到空闲时完成，热键路径保持温热。
            capture::spawn_overlay_watchdog(handle.clone());

            // OCR 引擎同理：启动后后台加载（首次含 21MB 模型下载），
            // 避免第一次点「OCR」干等十几秒。
            let ocr_app = handle.clone();
            std::thread::spawn(move || ocr::prewarm(&ocr_app));

            // 后台每日自动检查更新（间隔持久化在 settings.json 中）。
            updater::spawn_daily_scheduler(handle.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                let label = window.label().to_string();
                if let Some(id) = label.strip_prefix(pin::PIN_PREFIX) {
                    let app = window.app_handle();
                    if let Some(state) = app.try_state::<AppState>() {
                        if let Ok(mut pins) = state.pins.lock() {
                            pins.remove(id);
                        }
                    }
                } else if label == translate::TRANSLATE_LABEL {
                    let app = window.app_handle();
                    if let Some(state) = app.try_state::<AppState>() {
                        if let Ok(mut popup) = state.translate_popup.lock() {
                            *popup = None;
                        }
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("构建 SnapPin 失败")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                let quit = app.state::<AppState>().quit.load(Ordering::SeqCst);
                if !quit {
                    api.prevent_exit();
                }
            }
        });
}
