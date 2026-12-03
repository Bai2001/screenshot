//! 指针所在窗口的控件链（Windows 辅助功能树几何）。
//!
//! 只在指针停到某个窗口上时才被调用：以冻结快照里的那个顶层窗口为根，沿覆盖指针的
//! 那一条分支读 UIA 的边框，返回由深到浅的可选矩形链，末尾是冻结时的窗口矩形。
//! 这里只读几何：不取文本、不执行控件动作，也不为了「看清底下是什么」去临时隐藏遮罩。
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::LazyLock;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::{Rect, WindowTarget};
use crate::state::AppState;

/// 单次原生查询的预算，同时也是 UIA 的连接超时与事务超时。
///
/// 真实控件树（尤其 Chromium 系）首次被访问时会临时启用无障碍桥，一层枚举约 7ms，
/// 八九层加上同层兄弟就是几十到一百多毫秒；预算给宽一点，免得第一次悬停只拿到窗口框。
const QUERY_TIMEOUT: Duration = Duration::from_millis(500);
/// 等原生线程回报的上限：超时后前端保留窗口兜底，不为卡住的 provider 另开线程。
const REPLY_TIMEOUT: Duration = Duration::from_millis(1000);
const MAX_DEPTH: usize = 64;
/// 一次查询里保留的节点上限。每个节点只是一个 COM 引用，真正的限流是 `QUERY_TIMEOUT`；
/// 上限给得足够高，截断就不会悄悄把最深的分支剪掉（截断后 `is_better` 会拿残缺分支比较）。
const MAX_NODES: usize = 4096;
/// 可选层的最小宽高：更小的装饰与热点不作为滚轮停靠点。
const MIN_PICK_SIZE: i64 = 3;

/// 按需展开的控件树：节点用下标表示，遍历逻辑可以喂假树单测。
trait TreeSource {
    fn children(&mut self, node: usize) -> Vec<usize>;
    fn rect(&self, node: usize) -> Option<Rect>;
    fn offscreen(&self, node: usize) -> bool;
}

/// 一次遍历的时限与会话有效性检查。
struct Budget<'a> {
    deadline: Option<Instant>,
    alive: &'a dyn Fn() -> bool,
}

impl<'a> Budget<'a> {
    fn new(deadline: Option<Instant>, alive: &'a dyn Fn() -> bool) -> Self {
        Self { deadline, alive }
    }

    fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            || !(self.alive)()
    }
}

/// 半开命中：右边/下边像素属于相邻矩形，与前端自动命中保持一致。
fn contains(rect: Rect, x: i64, y: i64) -> bool {
    x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    let (w, h) = (right - left, bottom - top);
    if w <= 0 || h <= 0 {
        None
    } else {
        Some(Rect {
            x: left,
            y: top,
            w,
            h,
        })
    }
}

/// 沿覆盖指针的分支收集可选层，返回 `[最深可选控件, …, 窗口]`。
///
/// 真实应用的窗口根下常有几个互相覆盖的同层窗格（Chromium 的 `Intermediate D3D Window`
/// 与 `BrowserRootView`、终端的拖拽条与 XAML 内容层都这样），所以这里不因兄弟同时命中就
/// 停手，而是把每个覆盖指针的分支都走一遍，取「层数更多、末端更小」的那一条：真实的
/// 控件分支通常更深，空壳窗格没有子节点，自然落选。不可见分支整支跳过；没有边框的结构
/// 节点可以向下查，但不作为停靠层。
fn chain_for_point<S: TreeSource>(
    source: &mut S,
    root: usize,
    x: i64,
    y: i64,
    window: Rect,
    budget: &mut Budget<'_>,
) -> Vec<Rect> {
    let mut chain = deepest_branch(source, root, x, y, window, window, 0, budget);
    if chain.last() != Some(&window) {
        chain.push(window);
    }
    chain
}

fn area(rect: Rect) -> i64 {
    rect.w.saturating_mul(rect.h)
}

/// 候选分支更优：层数多者胜；层数相同取末端框更小（更具体）者。
fn is_better(candidate: &[Rect], best: &[Rect]) -> bool {
    let (Some(candidate_tip), Some(best_tip)) = (candidate.last(), best.last()) else {
        return !candidate.is_empty() && best.is_empty();
    };
    if candidate.len() != best.len() {
        return candidate.len() > best.len();
    }
    area(*candidate_tip) < area(*best_tip)
}

/// 递归走遍覆盖指针的分支，返回由深到浅的可选层（不含窗口）。
fn deepest_branch<S: TreeSource>(
    source: &mut S,
    node: usize,
    x: i64,
    y: i64,
    window: Rect,
    parent_frame: Rect,
    depth: usize,
    budget: &mut Budget<'_>,
) -> Vec<Rect> {
    if depth >= MAX_DEPTH || budget.expired() {
        return Vec::new();
    }
    let children = source.children(node);
    let mut best: Vec<Rect> = Vec::new();
    for child in children {
        if budget.expired() {
            break;
        }
        if source.offscreen(child) {
            continue;
        }
        let visible = match source.rect(child) {
            Some(rect) if rect.w > 0 && rect.h > 0 => {
                if !contains(rect, x, y) {
                    continue;
                }
                match intersect(rect, window).and_then(|r| intersect(r, parent_frame)) {
                    Some(visible) if visible.w >= MIN_PICK_SIZE && visible.h >= MIN_PICK_SIZE => {
                        Some(visible)
                    }
                    _ => continue,
                }
            }
            // 没有可用边框的结构层：仍可下探，自身不入链。
            _ => None,
        };
        let frame = visible.unwrap_or(parent_frame);
        let mut branch = deepest_branch(source, child, x, y, window, frame, depth + 1, budget);
        if let Some(visible) = visible {
            // 与更深一层同框的包装层不重复入链。
            if branch.last() != Some(&visible) {
                branch.push(visible);
            }
        }
        if is_better(&branch, &best) {
            best = branch;
        }
    }
    best
}

struct Job {
    target: WindowTarget,
    point: (i64, i64),
    deadline: Instant,
    seq: u64,
    app: AppHandle,
    reply: Sender<Vec<Rect>>,
}

impl Job {
    fn alive(&self) -> bool {
        super::is_seq_active(&self.app, self.seq)
    }
}

/// 串行处理原生查询的工作线程：同一时刻只有一项 UIA 事务，忙时排队而不是另开线程。
fn worker() -> Option<Sender<Job>> {
    static WORKER: LazyLock<Option<Sender<Job>>> = LazyLock::new(spawn_worker);
    WORKER.clone()
}

fn spawn_worker() -> Option<Sender<Job>> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("component-pick".to_string())
        .spawn(move || drain(rx))
        .ok()
        .map(|_| tx)
}

fn drain(rx: mpsc::Receiver<Job>) {
    #[cfg(windows)]
    win_uia::session(rx);
    #[cfg(not(windows))]
    for job in rx {
        let _ = job.reply.send(Vec::new());
    }
}

/// 查询指针处的控件链；任何不确定都退化成空数组，由前端用窗口兜底。
pub(crate) async fn query_at(app: &AppHandle, seq: u64, x: i64, y: i64) -> Vec<Rect> {
    if !super::is_seq_active(app, seq) {
        return Vec::new();
    }
    let Some(target) = snapshot_target(app, seq, x, y) else {
        return Vec::new();
    };
    let Some(worker) = worker() else {
        return Vec::new();
    };
    let (reply_tx, reply_rx) = mpsc::channel();
    let job = Job {
        target,
        point: (x, y),
        deadline: Instant::now() + QUERY_TIMEOUT,
        seq,
        app: app.clone(),
        reply: reply_tx,
    };
    if worker.send(job).is_err() {
        return Vec::new();
    }
    let rects = tauri::async_runtime::spawn_blocking(move || {
        reply_rx.recv_timeout(REPLY_TIMEOUT).unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    // 查询期间会话可能已经结束：过期结果一律不用。
    if !super::is_seq_active(app, seq) {
        return Vec::new();
    }
    rects
}

/// 从本轮快照取第一个覆盖指针的窗口，复制单个目标后立刻释放锁。
fn snapshot_target(app: &AppHandle, seq: u64, x: i64, y: i64) -> Option<WindowTarget> {
    let state = app.try_state::<AppState>()?;
    let guard = state.capture_windows.lock().ok()?;
    let (current, targets) = guard.as_ref()?;
    if *current != seq {
        return None;
    }
    targets
        .iter()
        .find(|target| contains(target.rect, x, y))
        .cloned()
}

#[cfg(windows)]
mod win_uia {
    use std::ffi::c_void;
    use std::sync::mpsc::Receiver;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
        IUIAutomationElement, IUIAutomationTreeWalker, UIA_BoundingRectanglePropertyId,
        UIA_IsOffscreenPropertyId,
    };
    use windows::core::Interface;

    use super::{
        Budget, Job, MAX_NODES, QUERY_TIMEOUT, Rect, TreeSource, chain_for_point, contains,
    };
    use crate::capture::win_windows;

    /// 专用线程的 COM 生命周期：初始化一次，随后只串行处理查询。
    pub(super) fn session(rx: Receiver<Job>) {
        // SAFETY: 该线程专用于 UIA，退出时成对反初始化。
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            for job in rx {
                let _ = job.reply.send(Vec::new());
            }
            return;
        }
        let session = Session::create();
        for job in rx {
            let rects = session
                .as_ref()
                .map(|session| session.query(&job))
                .unwrap_or_default();
            let _ = job.reply.send(rects);
        }
        // SAFETY: 与上面的 `CoInitializeEx` 成对。
        unsafe { CoUninitialize() };
    }

    struct Session {
        automation: IUIAutomation,
        walker: IUIAutomationTreeWalker,
        cache: IUIAutomationCacheRequest,
    }

    impl Session {
        fn create() -> Option<Self> {
            // SAFETY: 本线程已初始化 COM。
            let automation: IUIAutomation =
                unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }.ok()?;
            // 连接与事务各 250ms：卡住的 provider 只拖慢本次查询，不冻结整个线程。
            if let Ok(automation2) = automation.cast::<IUIAutomation2>() {
                let timeout = QUERY_TIMEOUT.as_millis() as u32;
                // SAFETY: 设置本客户端实例的超时，不影响进程内其它 UIA 使用者。
                unsafe {
                    let _ = automation2.SetConnectionTimeout(timeout);
                    let _ = automation2.SetTransactionTimeout(timeout);
                }
            }
            // SAFETY: 创建控件视图遍历器与缓存请求，只缓存边框与是否离屏两项属性。
            unsafe {
                let walker = automation.ControlViewWalker().ok()?;
                let cache = automation.CreateCacheRequest().ok()?;
                cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
                cache.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
                Some(Self {
                    automation,
                    walker,
                    cache,
                })
            }
        }

        fn query(&self, job: &Job) -> Vec<Rect> {
            let (x, y) = job.point;
            let window = job.target.rect;
            if !job.alive() || !contains(window, x, y) || !window_still_valid(job) {
                return Vec::new();
            }
            let hwnd = HWND(job.target.hwnd as *mut c_void);
            // SAFETY: 句柄在上面刚复核过，仍是快照里的那个窗口。
            let Ok(root) = (unsafe { self.automation.ElementFromHandle(hwnd) }) else {
                // 权限拒绝、provider 缺失或窗口已消失：只剩已经确认的窗口。
                return vec![window];
            };
            let mut arena = Arena {
                walker: &self.walker,
                cache: &self.cache,
                elements: vec![root],
                rects: vec![Some(window)],
                offscreen: vec![false],
            };
            let alive = || job.alive();
            let mut budget = Budget::new(Some(job.deadline), &alive);
            chain_for_point(&mut arena, 0, x, y, window, &mut budget)
        }
    }

    /// 控件树只在需要时逐层展开的缓存区：节点一旦加入就保持引用直到本次查询结束。
    struct Arena<'a> {
        walker: &'a IUIAutomationTreeWalker,
        cache: &'a IUIAutomationCacheRequest,
        elements: Vec<IUIAutomationElement>,
        rects: Vec<Option<Rect>>,
        offscreen: Vec<bool>,
    }

    impl TreeSource for Arena<'_> {
        fn children(&mut self, node: usize) -> Vec<usize> {
            let mut ids = Vec::new();
            let Some(parent) = self.elements.get(node).cloned() else {
                return ids;
            };
            // 控件视图遍历器自己跳过布局/代理节点，直接给出控件子节点；属性由缓存请求一次带回。
            // SAFETY: 沿控件视图取第一个子节点，再逐个取兄弟，都带同一缓存请求。
            let mut next = unsafe {
                self.walker
                    .GetFirstChildElementBuildCache(&parent, self.cache)
            }
            .ok();
            while let Some(child) = next {
                if self.elements.len() >= MAX_NODES {
                    break;
                }
                let rect = unsafe { child.CachedBoundingRectangle() }
                    .ok()
                    .map(|r| Rect {
                        x: i64::from(r.left),
                        y: i64::from(r.top),
                        w: i64::from(r.right) - i64::from(r.left),
                        h: i64::from(r.bottom) - i64::from(r.top),
                    });
                let offscreen = unsafe { child.CachedIsOffscreen() }
                    .map(|flag| flag.as_bool())
                    .unwrap_or(false);
                // SAFETY: 缓存请求已带上所需属性，兄弟只在同一父节点下顺序遍历。
                next = unsafe {
                    self.walker
                        .GetNextSiblingElementBuildCache(&child, self.cache)
                }
                .ok();
                self.rects.push(rect);
                self.offscreen.push(offscreen);
                self.elements.push(child);
                ids.push(self.elements.len() - 1);
            }
            ids
        }

        fn rect(&self, node: usize) -> Option<Rect> {
            self.rects.get(node).copied().flatten()
        }

        fn offscreen(&self, node: usize) -> bool {
            self.offscreen.get(node).copied().unwrap_or(false)
        }
    }

    /// 句柄仍属原进程、且未裁剪边框与快照一致，才认为控件坐标可信。
    fn window_still_valid(job: &Job) -> bool {
        let target = &job.target;
        if !win_windows::is_window(target.hwnd) {
            return false;
        }
        if win_windows::process_id(target.hwnd) != Some(target.pid) {
            return false;
        }
        win_windows::frame_rect(target.hwnd).as_ref() == Some(&target.raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Node {
        rect: Option<Rect>,
        offscreen: bool,
        children: Vec<usize>,
    }

    struct FakeTree {
        nodes: Vec<Node>,
    }

    impl TreeSource for FakeTree {
        fn children(&mut self, node: usize) -> Vec<usize> {
            self.nodes[node].children.clone()
        }

        fn rect(&self, node: usize) -> Option<Rect> {
            self.nodes[node].rect
        }

        fn offscreen(&self, node: usize) -> bool {
            self.nodes[node].offscreen
        }
    }

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        w: 400,
        h: 300,
    };

    fn rect(x: i64, y: i64, w: i64, h: i64) -> Rect {
        Rect { x, y, w, h }
    }

    fn node(rect: Option<Rect>, children: Vec<usize>) -> Node {
        Node {
            rect,
            offscreen: false,
            children,
        }
    }

    fn walk(tree: &mut FakeTree, x: i64, y: i64, window: Rect) -> Vec<Rect> {
        let alive = || true;
        let mut budget = Budget::new(None, &alive);
        chain_for_point(tree, 0, x, y, window, &mut budget)
    }

    /// 窗口 (0,0,400,300)、工具区 (10,30,220,80)、同框包装层、按钮 (30,40,16,16)。
    fn toolbar_tree() -> FakeTree {
        FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1, 3]),
                node(Some(rect(10, 30, 220, 80)), vec![2]),
                node(Some(rect(10, 30, 220, 80)), vec![4]),
                node(Some(rect(250, 30, 140, 80)), vec![]),
                node(Some(rect(30, 40, 16, 16)), vec![]),
            ],
        }
    }

    #[test]
    fn only_the_covering_branch_and_its_real_ancestors_are_returned() {
        let mut tree = toolbar_tree();
        assert_eq!(
            walk(&mut tree, 32, 42, WINDOW),
            vec![rect(30, 40, 16, 16), rect(10, 30, 220, 80), WINDOW]
        );
    }

    #[test]
    fn sibling_frames_outside_the_pointer_never_enter_the_chain() {
        let mut tree = toolbar_tree();
        // 指针落在同层另一个控件上：链里不能出现工具区或它的兄弟。
        assert_eq!(
            walk(&mut tree, 260, 40, WINDOW),
            vec![rect(250, 30, 140, 80), WINDOW]
        );
        for picked in walk(&mut tree, 260, 40, WINDOW) {
            assert!(picked.x >= WINDOW.x && picked.y >= WINDOW.y);
        }
    }

    #[test]
    fn negative_origin_windows_are_measured_in_desktop_pixels() {
        let window = rect(-200, -100, 400, 300);
        let mut tree = FakeTree {
            nodes: vec![
                node(Some(window), vec![1]),
                node(Some(rect(-150, -60, 100, 50)), vec![]),
            ],
        };
        assert_eq!(
            walk(&mut tree, -150, -60, window),
            vec![rect(-150, -60, 100, 50), window]
        );
        // 控件的右下边界像素不属于它：半开区间之外只剩窗口。
        assert_eq!(walk(&mut tree, -50, -10, window), vec![window]);
    }

    #[test]
    fn invisible_branches_are_skipped_entirely() {
        let mut tree = FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1, 2]),
                Node {
                    rect: Some(rect(10, 10, 100, 100)),
                    offscreen: true,
                    children: vec![3],
                },
                node(Some(rect(200, 200, 50, 50)), vec![]),
                node(Some(rect(20, 20, 10, 10)), vec![]),
            ],
        };
        assert_eq!(walk(&mut tree, 25, 25, WINDOW), vec![WINDOW]);
    }

    #[test]
    fn overlapping_siblings_prefer_the_deeper_more_specific_branch() {
        // 真实窗口根下常有两个同框窗格：一个是空壳（Chromium 的 D3D 窗格），另一个通向控件。
        let mut panes = FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1, 2]),
                node(Some(rect(0, 0, 400, 300)), vec![]),
                node(Some(rect(0, 0, 400, 300)), vec![3]),
                node(Some(rect(0, 0, 400, 300)), vec![4]),
                node(Some(rect(30, 40, 16, 16)), vec![]),
            ],
        };
        // 两个同框窗格与窗口本身矩形相同：去重后只剩按钮与窗口，但控件确实被选中。
        assert_eq!(
            walk(&mut panes, 32, 42, WINDOW),
            vec![rect(30, 40, 16, 16), WINDOW]
        );
        // 两个都没有更深的分支时，取末端更小的那个（更具体的控件）。
        let mut leaves = FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1, 2]),
                node(Some(rect(10, 30, 220, 80)), vec![]),
                node(Some(rect(20, 20, 200, 200)), vec![]),
            ],
        };
        assert_eq!(
            walk(&mut leaves, 30, 40, WINDOW),
            vec![rect(10, 30, 220, 80), WINDOW]
        );
    }

    #[test]
    fn rectless_structural_nodes_are_transparent_but_not_stops() {
        let mut tree = FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1]),
                node(None, vec![2]),
                node(Some(rect(30, 40, 16, 16)), vec![]),
            ],
        };
        assert_eq!(
            walk(&mut tree, 32, 42, WINDOW),
            vec![rect(30, 40, 16, 16), WINDOW]
        );
    }

    #[test]
    fn empty_or_tiny_nodes_fall_back_to_the_window() {
        // 没有任何子节点：只有窗口。
        let mut empty = FakeTree {
            nodes: vec![node(Some(WINDOW), vec![])],
        };
        assert_eq!(walk(&mut empty, 32, 42, WINDOW), vec![WINDOW]);
        // 只有 2px 热点：不作为停靠点，链里只剩窗口。
        let mut tiny = FakeTree {
            nodes: vec![
                node(Some(WINDOW), vec![1]),
                node(Some(rect(30, 40, 2, 2)), vec![]),
            ],
        };
        assert_eq!(walk(&mut tiny, 30, 40, WINDOW), vec![WINDOW]);
    }

    #[test]
    fn expired_budget_or_finished_session_returns_the_window_only() {
        let mut tree = toolbar_tree();
        let alive = || false;
        let mut budget = Budget::new(None, &alive);
        assert_eq!(
            chain_for_point(&mut tree, 0, 32, 42, WINDOW, &mut budget),
            vec![WINDOW]
        );
        let alive = || true;
        let past = Instant::now() - QUERY_TIMEOUT;
        let mut budget = Budget::new(Some(past), &alive);
        assert_eq!(
            chain_for_point(&mut tree, 0, 32, 42, WINDOW, &mut budget),
            vec![WINDOW]
        );
    }
}
