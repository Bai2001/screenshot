use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize};
use std::sync::{Mutex, OnceLock};

use crate::ocr::OcrEngine;

/// 一次截图会话：一个显示器一张整屏图（RGBA 原始像素，物理像素）。
///
/// 这里刻意不预编码 PNG：整屏 PNG 编码在开发构建下要几百毫秒到数秒，
/// 会直接拖慢遮罩出现的时机；改为前端请求时按需编码（各显示器并发）。
pub struct CaptureSession {
    /// 本轮抓屏序号（与事件载荷里的 `seq` 一致，用于丢弃迟到的旧图）。
    pub seq: u64,
    pub raw: std::sync::Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub origin_x: i32,
    pub origin_y: i32,
}

/// 常驻遮罩对应的显示器几何布局（缩放率用千分比整数表示，避免浮点比较误差）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlaySlot {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale_milli: u32,
}

/// 本轮抓屏的多屏就绪屏障：所有遮罩均绘制好暗色底后再统一 show，避免一前一后出现。
#[derive(Default)]
pub struct OverlayBarrier {
    seq: u64,
    expected: HashSet<String>,
    ready: HashSet<String>,
    shown: bool,
}

impl OverlayBarrier {
    pub fn reset(&mut self, seq: u64, expected: impl IntoIterator<Item = String>) {
        self.seq = seq;
        self.expected = expected.into_iter().collect();
        self.ready.clear();
        self.shown = false;
    }

    /// 标记某个遮罩已就绪；当本轮所有期望遮罩均就绪时返回待显示列表（只触发一次）。
    pub fn mark_ready(&mut self, seq: u64, label: &str) -> Option<Vec<String>> {
        if self.seq != seq || self.shown || !self.expected.contains(label) {
            return None;
        }
        self.ready.insert(label.to_string());
        if self.expected.is_subset(&self.ready) {
            self.shown = true;
            return Some(self.expected.iter().cloned().collect());
        }
        None
    }

    /// 超时兜底：若本轮尚未统一显示，则标记已显示并返回全部期望遮罩。
    pub fn force_show(&mut self, seq: u64) -> Option<Vec<String>> {
        if self.seq != seq || self.shown || self.expected.is_empty() {
            return None;
        }
        self.shown = true;
        Some(self.expected.iter().cloned().collect())
    }

    pub fn clear(&mut self) {
        self.expected.clear();
        self.ready.clear();
        self.shown = true;
    }
}

/// 空闲巡检状态：连续失配轮次 + 上次重建时刻，避免显示器枚举抖动时反复销毁遮罩。
#[derive(Default)]
pub struct OverlaySync {
    pub strikes: u32,
    pub last_rebuild: Option<std::time::Instant>,
}

/// 一张贴图窗口持有的图片。
pub struct PinImage {
    pub annotated_png: Vec<u8>,
    pub original_png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub struct AppState {
    pub captures: Mutex<HashMap<String, CaptureSession>>,
    /// 本轮顶层窗口快照（序号 + 目标），控件链查询据此确认会话与窗口身份。
    pub capture_windows: Mutex<Option<(u64, Vec<crate::capture::WindowTarget>)>>,
    pub overlay_layout: Mutex<Vec<OverlaySlot>>,
    /// 空闲巡检发现的遮罩失配轮次与上次重建时刻（连续两轮失配才动手，且节流）。
    pub overlay_sync: Mutex<OverlaySync>,
    pub overlay_barrier: Mutex<OverlayBarrier>,
    /// 收起后「各屏内容已刷成透明」的屏障：收齐全部遮罩的确认才认为屏上无旧帧。
    pub overlay_blank_barrier: Mutex<OverlayBarrier>,
    pub overlays_revealed: AtomicBool,
    /// 遮罩上可能还留着上一轮的旧帧（揭示过、前端尚未确认已刷成透明）。
    pub overlays_stale: AtomicBool,
    /// 按下热键那一刻的前台窗口句柄，遮罩收起后把焦点还回去。
    pub overlay_return_focus: AtomicIsize,
    pub capture_lock: Mutex<()>,
    pub ocr_init: Mutex<()>,
    pub pins: Mutex<HashMap<String, PinImage>>,
    pub translate_popup: Mutex<Option<crate::translate::TranslateResult>>,
    pub ocr: OnceLock<Mutex<OcrEngine>>,
    /// 当前生效的截图热键字符串。
    pub capture_hotkey: Mutex<String>,
    pub quit: AtomicBool,
}

impl AppState {
    pub fn new(capture_hotkey: String) -> Self {
        Self {
            captures: Mutex::new(HashMap::new()),
            capture_windows: Mutex::new(None),
            overlay_layout: Mutex::new(Vec::new()),
            overlay_sync: Mutex::new(OverlaySync::default()),
            overlay_barrier: Mutex::new(OverlayBarrier::default()),
            overlay_blank_barrier: Mutex::new(OverlayBarrier::default()),
            overlays_revealed: AtomicBool::new(false),
            overlays_stale: AtomicBool::new(false),
            overlay_return_focus: AtomicIsize::new(0),
            capture_lock: Mutex::new(()),
            ocr_init: Mutex::new(()),
            pins: Mutex::new(HashMap::new()),
            translate_popup: Mutex::new(None),
            ocr: OnceLock::new(),
            capture_hotkey: Mutex::new(capture_hotkey),
            quit: AtomicBool::new(false),
        }
    }
}
