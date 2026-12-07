use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::settings;
use crate::state::AppState;

pub const DAILY_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const SETTINGS_OPEN_COOLDOWN_SECS: u64 = 30 * 60;
pub const STARTUP_DELAY_SECS: u64 = 15;
pub const SCHEDULER_POLL_SECS: u64 = 30 * 60;
pub const EVENT_STATE_CHANGED: &str = "updater-state-changed";

const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckTrigger {
    Scheduled,
    SettingsOpen,
    Manual,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        notes: Option<String>,
        #[serde(rename = "pubDate")]
        pub_date: Option<String>,
    },
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Installing {
        version: String,
    },
    Error {
        message: String,
    },
}

impl UpdateStatus {
    fn available_version(&self) -> Option<&str> {
        match self {
            Self::Available { version, .. }
            | Self::Downloading { version, .. }
            | Self::Installing { version } => Some(version.as_str()),
            _ => None,
        }
    }

    fn is_in_flight(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Installing { .. }
        )
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnapshot {
    pub current_version: String,
    pub auto_check: bool,
    pub last_checked_at: Option<u64>,
    pub status: UpdateStatus,
}

struct UpdaterInner {
    current_version: String,
    status: UpdateStatus,
    pending: Option<Update>,
    last_tray_version: Option<String>,
}

pub struct UpdaterState {
    inner: Mutex<UpdaterInner>,
}

impl UpdaterState {
    pub fn new(current_version: String) -> Self {
        Self {
            inner: Mutex::new(UpdaterInner {
                current_version,
                status: UpdateStatus::Idle,
                pending: None,
                last_tray_version: None,
            }),
        }
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn should_run_check(
    trigger: CheckTrigger,
    auto_check: bool,
    last_checked_at: Option<u64>,
    now_secs: u64,
    current_status: &UpdateStatus,
) -> bool {
    if current_status.is_in_flight() {
        return false;
    }
    if trigger == CheckTrigger::Manual {
        return true;
    }
    if !auto_check {
        return false;
    }
    if matches!(current_status, UpdateStatus::Available { .. }) {
        return false;
    }
    let min_interval = match trigger {
        CheckTrigger::Scheduled => DAILY_INTERVAL_SECS,
        CheckTrigger::SettingsOpen => SETTINGS_OPEN_COOLDOWN_SECS,
        CheckTrigger::Manual => 0,
    };
    match last_checked_at {
        None => true,
        Some(last) => now_secs < last || now_secs - last >= min_interval,
    }
}

fn build_snapshot(app: &AppHandle) -> UpdateSnapshot {
    let config = settings::read_update_config(app);
    let state = app.state::<UpdaterState>();
    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    UpdateSnapshot {
        current_version: inner.current_version.clone(),
        auto_check: config.auto_check,
        last_checked_at: config.last_checked_at,
        status: inner.status.clone(),
    }
}

fn emit_snapshot(app: &AppHandle) -> UpdateSnapshot {
    let config = settings::read_update_config(app);
    let (snapshot, next_tray) = {
        let state = app.state::<UpdaterState>();
        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = UpdateSnapshot {
            current_version: inner.current_version.clone(),
            auto_check: config.auto_check,
            last_checked_at: config.last_checked_at,
            status: inner.status.clone(),
        };
        let next_version = inner.status.available_version().map(str::to_string);
        let tray_changed = if inner.last_tray_version != next_version {
            inner.last_tray_version = next_version.clone();
            Some(next_version)
        } else {
            None
        };
        (snapshot, tray_changed)
    };

    let _ = app.emit(EVENT_STATE_CHANGED, &snapshot);
    if let Some(version) = next_tray {
        crate::refresh_tray_menu(app, version.as_deref());
    }
    snapshot
}

pub async fn run_check(app: AppHandle, trigger: CheckTrigger) -> Result<UpdateSnapshot, String> {
    let now = unix_now_secs();
    let config = settings::read_update_config(&app);

    let prev_status = {
        let state = app.state::<UpdaterState>();
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "更新状态锁被污染".to_string())?;
        if !should_run_check(
            trigger,
            config.auto_check,
            config.last_checked_at,
            now,
            &inner.status,
        ) {
            return Ok(UpdateSnapshot {
                current_version: inner.current_version.clone(),
                auto_check: config.auto_check,
                last_checked_at: config.last_checked_at,
                status: inner.status.clone(),
            });
        }
        let prev = inner.status.clone();
        inner.status = UpdateStatus::Checking;
        prev
    };

    emit_snapshot(&app);

    let check_result = match app.updater() {
        Ok(updater) => updater
            .check()
            .await
            .map_err(|e| format!("检查更新失败：{e}")),
        Err(e) => Err(format!("初始化更新器失败：{e}")),
    };

    match check_result {
        Ok(Some(update)) => {
            let version = update.version.clone();
            let notes = update
                .body
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let pub_date = update.date.map(|d| d.to_string());
            let _ = settings::write_last_checked_at(&app, unix_now_secs());
            {
                let state = app.state::<UpdaterState>();
                let mut inner = state
                    .inner
                    .lock()
                    .map_err(|_| "更新状态锁被污染".to_string())?;
                inner.status = UpdateStatus::Available {
                    version,
                    notes,
                    pub_date,
                };
                inner.pending = Some(update);
            }
            Ok(emit_snapshot(&app))
        }
        Ok(None) => {
            let _ = settings::write_last_checked_at(&app, unix_now_secs());
            {
                let state = app.state::<UpdaterState>();
                let mut inner = state
                    .inner
                    .lock()
                    .map_err(|_| "更新状态锁被污染".to_string())?;
                inner.status = UpdateStatus::UpToDate;
                inner.pending = None;
            }
            Ok(emit_snapshot(&app))
        }
        Err(err_msg) => {
            if trigger == CheckTrigger::Manual {
                {
                    let state = app.state::<UpdaterState>();
                    let mut inner = state
                        .inner
                        .lock()
                        .map_err(|_| "更新状态锁被污染".to_string())?;
                    inner.status = UpdateStatus::Error { message: err_msg };
                }
                Ok(emit_snapshot(&app))
            } else {
                eprintln!("自动检查更新失败：{err_msg}");
                {
                    let state = app.state::<UpdaterState>();
                    let mut inner = state
                        .inner
                        .lock()
                        .map_err(|_| "更新状态锁被污染".to_string())?;
                    inner.status = prev_status;
                }
                Ok(emit_snapshot(&app))
            }
        }
    }
}

#[tauri::command]
pub fn get_update_state(app: AppHandle) -> UpdateSnapshot {
    build_snapshot(&app)
}

#[tauri::command]
pub fn set_auto_check_update(app: AppHandle, enabled: bool) -> Result<UpdateSnapshot, String> {
    settings::write_auto_check(&app, enabled)?;
    Ok(emit_snapshot(&app))
}

#[tauri::command]
pub async fn check_update(app: AppHandle, trigger: CheckTrigger) -> Result<UpdateSnapshot, String> {
    run_check(app, trigger).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let pending = {
        let state = app.state::<UpdaterState>();
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "更新状态锁被污染".to_string())?;
        if matches!(
            inner.status,
            UpdateStatus::Downloading { .. } | UpdateStatus::Installing { .. }
        ) {
            return Err("正在下载或安装更新，请稍候".to_string());
        }
        inner.pending.take()
    };

    let update = match pending {
        Some(update) => update,
        None => {
            let updater = app
                .updater()
                .map_err(|e| format!("初始化更新器失败：{e}"))?;
            match updater
                .check()
                .await
                .map_err(|e| format!("检查更新失败：{e}"))?
            {
                Some(update) => update,
                None => {
                    {
                        let state = app.state::<UpdaterState>();
                        let mut inner = state
                            .inner
                            .lock()
                            .map_err(|_| "更新状态锁被污染".to_string())?;
                        inner.status = UpdateStatus::UpToDate;
                    }
                    emit_snapshot(&app);
                    return Err("当前已是最新版本".to_string());
                }
            }
        }
    };

    let version = update.version.clone();
    {
        let state = app.state::<UpdaterState>();
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "更新状态锁被污染".to_string())?;
        inner.status = UpdateStatus::Downloading {
            version: version.clone(),
            downloaded: 0,
            total: None,
        };
    }
    emit_snapshot(&app);

    let mut downloaded: u64 = 0;
    let mut last_total: Option<u64> = None;
    let mut last_emit = Instant::now()
        .checked_sub(PROGRESS_EMIT_INTERVAL)
        .unwrap_or_else(Instant::now);

    let progress_app = app.clone();
    let progress_version = version.clone();
    let finish_app = app.clone();
    let finish_version = version.clone();

    let bytes = match update
        .download(
            move |chunk_len, content_len| {
                downloaded += chunk_len as u64;
                if content_len.is_some() {
                    last_total = content_len;
                }
                if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                    last_emit = Instant::now();
                    if let Ok(mut inner) = progress_app.state::<UpdaterState>().inner.lock() {
                        inner.status = UpdateStatus::Downloading {
                            version: progress_version.clone(),
                            downloaded,
                            total: last_total,
                        };
                    }
                    emit_snapshot(&progress_app);
                }
            },
            move || {
                if let Ok(mut inner) = finish_app.state::<UpdaterState>().inner.lock() {
                    let final_total = match inner.status {
                        UpdateStatus::Downloading { total, .. } => total,
                        _ => None,
                    };
                    if let Some(total) = final_total {
                        inner.status = UpdateStatus::Downloading {
                            version: finish_version.clone(),
                            downloaded: total,
                            total: Some(total),
                        };
                    }
                }
                emit_snapshot(&finish_app);
            },
        )
        .await
    {
        Ok(bytes) => bytes,
        Err(err) => {
            let message = format!("下载更新失败：{err}");
            {
                let state = app.state::<UpdaterState>();
                let mut inner = state
                    .inner
                    .lock()
                    .map_err(|_| "更新状态锁被污染".to_string())?;
                inner.pending = Some(update);
                inner.status = UpdateStatus::Error {
                    message: message.clone(),
                };
            }
            emit_snapshot(&app);
            return Err(message);
        }
    };

    {
        let state = app.state::<UpdaterState>();
        let mut inner = state
            .inner
            .lock()
            .map_err(|_| "更新状态锁被污染".to_string())?;
        inner.status = UpdateStatus::Installing {
            version: version.clone(),
        };
    }
    emit_snapshot(&app);

    app.state::<AppState>().quit.store(true, Ordering::SeqCst);
    if let Err(err) = update.install(bytes) {
        app.state::<AppState>().quit.store(false, Ordering::SeqCst);
        let message = format!("安装更新失败：{err}");
        {
            let state = app.state::<UpdaterState>();
            let mut inner = state
                .inner
                .lock()
                .map_err(|_| "更新状态锁被污染".to_string())?;
            inner.pending = Some(update);
            inner.status = UpdateStatus::Error {
                message: message.clone(),
            };
        }
        emit_snapshot(&app);
        return Err(message);
    }

    app.exit(0);
    Ok(())
}

fn sleep_until_quit(app: &AppHandle, secs: u64) -> bool {
    for _ in 0..secs {
        if app.state::<AppState>().quit.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    app.state::<AppState>().quit.load(Ordering::SeqCst)
}

pub fn spawn_daily_scheduler(app: AppHandle) {
    std::thread::spawn(move || {
        if sleep_until_quit(&app, STARTUP_DELAY_SECS) {
            return;
        }
        loop {
            let _ = tauri::async_runtime::block_on(run_check(
                app.clone(),
                CheckTrigger::Scheduled,
            ));
            if sleep_until_quit(&app, SCHEDULER_POLL_SECS) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_run_check_respects_auto_check_and_manual_override() {
        assert!(!should_run_check(
            CheckTrigger::Scheduled,
            false,
            None,
            1_000_000,
            &UpdateStatus::Idle,
        ));
        assert!(!should_run_check(
            CheckTrigger::SettingsOpen,
            false,
            None,
            1_000_000,
            &UpdateStatus::Idle,
        ));
        assert!(should_run_check(
            CheckTrigger::Manual,
            false,
            Some(999_999),
            1_000_000,
            &UpdateStatus::Idle,
        ));
    }

    #[test]
    fn should_run_check_enforces_daily_and_cooldown_intervals() {
        let now = 2_000_000;
        assert!(should_run_check(
            CheckTrigger::Scheduled,
            true,
            None,
            now,
            &UpdateStatus::Idle,
        ));
        assert!(!should_run_check(
            CheckTrigger::Scheduled,
            true,
            Some(now - (DAILY_INTERVAL_SECS - 1)),
            now,
            &UpdateStatus::UpToDate,
        ));
        assert!(should_run_check(
            CheckTrigger::Scheduled,
            true,
            Some(now - DAILY_INTERVAL_SECS),
            now,
            &UpdateStatus::UpToDate,
        ));
        assert!(should_run_check(
            CheckTrigger::Scheduled,
            true,
            Some(now + 100),
            now,
            &UpdateStatus::Idle,
        ));

        assert!(should_run_check(
            CheckTrigger::SettingsOpen,
            true,
            None,
            now,
            &UpdateStatus::Idle,
        ));
        assert!(!should_run_check(
            CheckTrigger::SettingsOpen,
            true,
            Some(now - (SETTINGS_OPEN_COOLDOWN_SECS - 1)),
            now,
            &UpdateStatus::UpToDate,
        ));
        assert!(should_run_check(
            CheckTrigger::SettingsOpen,
            true,
            Some(now - SETTINGS_OPEN_COOLDOWN_SECS),
            now,
            &UpdateStatus::UpToDate,
        ));
    }

    #[test]
    fn should_run_check_blocks_in_flight_and_preserves_available_on_auto() {
        let in_flight_states = [
            UpdateStatus::Checking,
            UpdateStatus::Downloading {
                version: "0.2.0".to_string(),
                downloaded: 10,
                total: Some(100),
            },
            UpdateStatus::Installing {
                version: "0.2.0".to_string(),
            },
        ];
        for status in &in_flight_states {
            assert!(!should_run_check(
                CheckTrigger::Manual,
                true,
                None,
                1_000_000,
                status,
            ));
            assert!(!should_run_check(
                CheckTrigger::Scheduled,
                true,
                None,
                1_000_000,
                status,
            ));
        }

        let available = UpdateStatus::Available {
            version: "0.2.0".to_string(),
            notes: Some("notes".to_string()),
            pub_date: None,
        };
        assert!(!should_run_check(
            CheckTrigger::Scheduled,
            true,
            None,
            1_000_000,
            &available,
        ));
        assert!(!should_run_check(
            CheckTrigger::SettingsOpen,
            true,
            None,
            1_000_000,
            &available,
        ));
        assert!(should_run_check(
            CheckTrigger::Manual,
            true,
            None,
            1_000_000,
            &available,
        ));
    }

    #[test]
    fn update_snapshot_serializes_expected_camel_case_shape() {
        let snapshot = UpdateSnapshot {
            current_version: "0.1.0".to_string(),
            auto_check: true,
            last_checked_at: Some(1_700_000_000),
            status: UpdateStatus::Available {
                version: "0.2.0".to_string(),
                notes: Some("fix bugs".to_string()),
                pub_date: Some("2026-12-07T00:00:00Z".to_string()),
            },
        };
        let value = serde_json::to_value(&snapshot).expect("serialize snapshot");
        assert_eq!(value["currentVersion"], "0.1.0");
        assert_eq!(value["autoCheck"], true);
        assert_eq!(value["lastCheckedAt"], 1_700_000_000);
        assert_eq!(value["status"]["kind"], "available");
        assert_eq!(value["status"]["version"], "0.2.0");
        assert_eq!(value["status"]["notes"], "fix bugs");
        assert_eq!(value["status"]["pubDate"], "2026-12-07T00:00:00Z");
    }
}
