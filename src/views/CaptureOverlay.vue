<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { save } from "@tauri-apps/plugin-dialog";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";

import ColorLoupe from "../components/ColorLoupe.vue";
import OcrTextLayer from "../components/OcrTextLayer.vue";
import ToastHost from "../components/ToastHost.vue";
import ToolBar from "../components/ToolBar.vue";
import TranslatePanel from "../components/TranslatePanel.vue";
import {
  COLOR_PRESETS,
  WIDTH_PRESETS,
  createStroke,
  drawStrokes,
  textFontSize,
  type Stroke,
  type Tool,
} from "../lib/annotate";
import {
  COLOR_FORMAT_STORAGE_KEY,
  formatColor,
  nextColorFormat,
  normalizeColorFormat,
  sampleRgbaPixel,
  type ColorFormat,
  type RgbColor,
} from "../lib/color";
import {
  clampRectBounds,
  cursorForSelectionHit,
  findWindowAtPoint,
  hitTestSelection,
  intersectRect,
  moveRect,
  normalizeRect,
  placeToolbarNearSelection,
  pointInRect,
  pointInRectHalfOpen,
  resizeRect,
  type PhysRect,
  type ResizeHandle,
  type SelectionHit,
} from "../lib/geometry";
import { ComponentPicker, type PickPoint } from "../lib/componentPick";
import {
  DEFAULT_HOTKEYS,
  isCtrlCShortcut,
  loadHotkeysFromStore,
  matchesShortcut,
  type HotkeySettings,
} from "../lib/hotkeys";
import {
  api,
  currentLabel,
  screenshotFileName,
  type CaptureAction,
  type CaptureClear,
  type CaptureReveal,
  type CaptureSelectionSync,
  type CaptureStart,
  type MonitorRect,
  type OcrLine,
  type TranslateResult,
} from "../lib/ipc";
import { normalizeTheme, resolveEffectiveTheme } from "../lib/theme";
import { toast, toastError } from "../lib/toast";

const label = currentLabel();
const monitor = label.replace(/^capture-/, "");
let unlisten: UnlistenFn | undefined;
/** 已接受的最大抓屏序号：丢弃迟到的旧会话事件（连按热键会并发多轮抓屏）。 */
let lastSeq = 0;

const overlayEl = ref<HTMLDivElement | null>(null);
const frozenCanvasEl = ref<HTMLCanvasElement | null>(null);
const canvasEl = ref<HTMLCanvasElement | null>(null);
const textInputEl = ref<HTMLInputElement | null>(null);

const phys = ref({ width: 0, height: 0 });
const monitorOrigin = ref({ x: 0, y: 0 });
const monitors = ref<MonitorRect[]>([]);
const windows = ref<PhysRect[]>([]);
const dpr = ref(window.devicePixelRatio || 1);
const revealed = ref(false);

const selection = ref<PhysRect | null>(null);
const hoverRect = ref<PhysRect | null>(null);
const hotkeys = ref<HotkeySettings>({ ...DEFAULT_HOTKEYS });
const selectionOwner = ref(monitor);
const selectionDragging = ref(false);
const strokes = ref<Stroke[]>([]);
const redoStack = ref<Stroke[]>([]);
const tool = shallowRef<Tool | null>(null);
const hoverHit = shallowRef<SelectionHit | null>(null);
const hoverInsideSelection = shallowRef(false);
const color = ref(COLOR_PRESETS[0] ?? "#FF3B30");
const width = ref(WIDTH_PRESETS[1] ?? 4);

function pickTool(next: Tool): void {
  tool.value = tool.value === next ? null : next;
}

let syncRaf = 0;
let pendingSync: CaptureSelectionSync | null = null;
let frozenPixels: Uint8ClampedArray | null = null;
let frozenWidth = 0;
let frozenHeight = 0;

function loadColorFormat(): ColorFormat {
  try {
    return normalizeColorFormat(localStorage.getItem(COLOR_FORMAT_STORAGE_KEY));
  } catch {
    return "hex";
  }
}

const colorFormat = ref<ColorFormat>(loadColorFormat());
const picker = ref<{
  localX: number;
  localY: number;
  clientX: number;
  clientY: number;
  color: RgbColor;
} | null>(null);

type DragState =
  | { mode: "select"; start: { x: number; y: number }; candidate: PhysRect | null; moved: boolean }
  | { mode: "draw"; start: { x: number; y: number }; stroke: Stroke }
  | { mode: "move"; start: { x: number; y: number }; startRect: PhysRect; moved: boolean }
  | {
      mode: "resize";
      handle: ResizeHandle;
      start: { x: number; y: number };
      startRect: PhysRect;
      moved: boolean;
    };

const drag = shallowRef<DragState | null>(null);
const textInput = ref<{ x: number; y: number; value: string } | null>(null);

const ocrLines = ref<OcrLine[]>([]);
const ocrBusy = ref(false);
const ocrVisible = ref(true);
const translating = ref(false);
const translation = ref<TranslateResult | null>(null);
const translateOpen = ref(false);
const busy = ref(false);

const dprOf = (): number => (dpr.value > 0 ? dpr.value : 1);

const localMonitorRect = computed<PhysRect>(() => ({
  x: monitorOrigin.value.x,
  y: monitorOrigin.value.y,
  w: phys.value.width,
  h: phys.value.height,
}));

const desktopBounds = computed<PhysRect>(() => {
  if (monitors.value.length === 0) return localMonitorRect.value;
  let minX = Number.POSITIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (const m of monitors.value) {
    minX = Math.min(minX, m.x);
    minY = Math.min(minY, m.y);
    maxX = Math.max(maxX, m.x + m.w);
    maxY = Math.max(maxY, m.y + m.h);
  }
  return { x: minX, y: minY, w: Math.max(0, maxX - minX), h: Math.max(0, maxY - minY) };
});

function monitorRect(m: MonitorRect): PhysRect {
  return { x: m.x, y: m.y, w: m.w, h: m.h };
}

function monitorForPoint(x: number, y: number): MonitorRect | undefined {
  return monitors.value.find((m) => x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h);
}

const localSelection = computed<PhysRect | null>(() => {
  const sel = selection.value;
  if (!sel || sel.w <= 0 || sel.h <= 0) return null;
  return intersectRect(sel, localMonitorRect.value);
});

const localHoverRect = computed<PhysRect | null>(() => {
  const hover = hoverRect.value;
  if (!hover || selection.value) return null;
  return intersectRect(hover, localMonitorRect.value);
});

const activeLocalRect = computed(() => localSelection.value ?? localHoverRect.value);

function sameRect(a: PhysRect | null, b: PhysRect | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
}

/** 指针停在原地这么久才重新细化一次，用来在已确认的控件内部继续下探更小的热点。 */
const COMPONENT_PICK_SETTLE_MS = 120;

const componentPicker = new ComponentPicker();
let settleTimer = 0;
let pickTarget: PickPoint | null = null;
let pointerPoint: PickPoint | null = null;

/** 撤销待办并让在途回复失效（按下、离开、会话结束、别屏已选）。 */
function cancelComponentPick(): void {
  if (settleTimer !== 0) clearTimeout(settleTimer);
  settleTimer = 0;
  pickTarget = null;
  componentPicker.invalidate();
}

function canPick(): boolean {
  return revealed.value && !selection.value && !drag.value && !busy.value && !textInput.value;
}

/** 当前链里包含该点的框（从当前层级往浅处找）；没有就返回 null，交回窗口/显示器兜底。 */
function componentHoverAt(point: PickPoint): PhysRect | null {
  return componentPicker.containing(point);
}

/** 刷新悬停框：优先已确认的控件，其次窗口，最后所在显示器。 */
function applyHoverRect(point: PickPoint): void {
  const next =
    componentHoverAt(point) ??
    findWindowAtPoint(windows.value, monitors.value.map(monitorRect), point.x, point.y);
  if (sameRect(next, hoverRect.value)) return;
  hoverRect.value = next;
  redraw();
}

/** 停稳后重新问一次同一个点，把已确认控件内部更小的热点找出来。 */
function armSettleTimer(): void {
  if (settleTimer !== 0) clearTimeout(settleTimer);
  settleTimer = window.setTimeout(() => {
    settleTimer = 0;
    if (!canPick() || !pointerPoint) return;
    pickTarget = pointerPoint;
    // 有查询在飞就别清坐标记忆：清掉会让刚回来的有效回复被判过期，白等一轮。
    if (componentPicker.busy) return;
    componentPicker.allowRequery();
    void requestComponentChain();
  }, COMPONENT_PICK_SETTLE_MS);
}

/**
 * 指针移到某个点：立刻问后端，不再攒 40ms。
 *
 * 指针还在已确认控件的框里就不问，等停稳再补一次，避免为每个像素打一次原生查询；
 * 一屏只允许一个在途查询，移动中新的点覆盖旧的待查点。
 */
function scheduleComponentPick(point: PickPoint): void {
  if (!canPick() || lastSeq === 0) return;
  pointerPoint = point;
  componentPicker.notePointer(point);
  const deepest = componentPicker.deepest;
  if (deepest && pointInRectHalfOpen(deepest, point.x, point.y)) {
    // 这个像素已经问过了就不再排细化，避免指针不动时每 120ms 打一次原生查询。
    if (!componentPicker.requestedAt(point)) armSettleTimer();
    return;
  }
  pickTarget = point;
  // 指针已经离开这片控件：之前排的停稳细化作废，免得它稍后清掉在途查询的坐标记忆。
  if (settleTimer !== 0) {
    clearTimeout(settleTimer);
    settleTimer = 0;
  }
  if (!componentPicker.busy) void requestComponentChain();
}

/** 结果回来后如果还有更新的待查点，接着查那一个。 */
function flushPendingPick(): void {
  if (!pickTarget || componentPicker.busy || !canPick()) return;
  if (componentPicker.requestedAt(pickTarget)) {
    pickTarget = null;
    return;
  }
  void requestComponentChain();
}

async function requestComponentChain(): Promise<void> {
  const point = pickTarget;
  pickTarget = null;
  if (!point) {
    flushPendingPick();
    return;
  }
  if (!canPick() || lastSeq === 0) return;
  const seq = lastSeq;
  const token = componentPicker.beginRequest(seq, point);
  if (token === null) return;
  try {
    const rects = await api.getComponentChain(seq, point.x, point.y);
    // 移动中回复可能对应上一个像素，按当前指针重新落一次悬停框。
    if (componentPicker.accept(token, seq, point, rects)) applyHoverRect(pointerPoint ?? point);
  } catch {
    // 后端出错就当作这一次没有控件：作废待办，保留窗口兜底。
    componentPicker.invalidate();
  } finally {
    flushPendingPick();
  }
}

const ocrOrigin = computed<PhysRect | null>(() => {
  const sel = selection.value;
  if (!sel) return null;
  return {
    x: sel.x - monitorOrigin.value.x,
    y: sel.y - monitorOrigin.value.y,
    w: sel.w,
    h: sel.h,
  };
});

const toolbarMonitor = computed<string | null>(() => {
  const sel = selection.value;
  if (!sel || sel.w <= 0 || sel.h <= 0) return null;
  if (monitors.value.length <= 1) return monitor;
  // 优先把工具条放在选区右下角所在屏；若落在异形拼接盲区，依次回退到左下角、当前操作屏或任意相交屏。
  const br = monitorForPoint(sel.x + sel.w - 1, sel.y + sel.h - 1);
  if (br) return br.monitor;
  const bl = monitorForPoint(sel.x, sel.y + sel.h - 1);
  if (bl) return bl.monitor;
  const ownerHit = monitors.value.find(
    (m) => m.monitor === selectionOwner.value && intersectRect(sel, monitorRect(m)) !== null,
  );
  if (ownerHit) return ownerHit.monitor;
  const anyHit = monitors.value.find((m) => intersectRect(sel, monitorRect(m)) !== null);
  return anyHit?.monitor ?? selectionOwner.value;
});

const showToolbar = computed(() =>
  Boolean(
    selection.value &&
    selection.value.w > 0 &&
    selection.value.h > 0 &&
    !selectionDragging.value &&
    drag.value?.mode !== "select" &&
    drag.value?.mode !== "resize" &&
    drag.value?.mode !== "move" &&
    toolbarMonitor.value === monitor,
  ),
);

const showColorLoupe = computed(() =>
  Boolean(
    picker.value &&
    revealed.value &&
    !busy.value &&
    !textInput.value &&
    (!selection.value || drag.value?.mode === "select" || drag.value?.mode === "resize"),
  ),
);

const loupeViewSize = computed(() => ({
  width: overlayEl.value?.clientWidth || window.innerWidth || phys.value.width / dprOf(),
  height: overlayEl.value?.clientHeight || window.innerHeight || phys.value.height / dprOf(),
}));

const imageStyle = computed(() => ({
  width: `${phys.value.width / dprOf()}px`,
  height: `${phys.value.height / dprOf()}px`,
}));

const canvasCursor = computed(() => {
  const current = drag.value;
  if (current) {
    if (current.mode === "resize") return cursorForSelectionHit(current.handle);
    if (current.mode === "move") return "move";
    return "crosshair";
  }
  if (selection.value) {
    if (hoverHit.value) return cursorForSelectionHit(hoverHit.value);
    if (hoverInsideSelection.value && tool.value === "text") return "text";
  }
  return "crosshair";
});

const canvasStyle = computed(() => ({
  ...imageStyle.value,
  cursor: canvasCursor.value,
}));

const toolbarPlacement = computed(() => {
  const local = localSelection.value;
  const sel = selection.value;
  if (!local || !sel) return null;
  const d = dprOf();
  const viewW = overlayEl.value?.clientWidth || window.innerWidth;
  const viewH = overlayEl.value?.clientHeight || window.innerHeight;
  return placeToolbarNearSelection({
    local: {
      x: (local.x - monitorOrigin.value.x) / d,
      y: (local.y - monitorOrigin.value.y) / d,
      w: local.w / d,
      h: local.h / d,
    },
    selectionStartsLeftOfView: sel.x < monitorOrigin.value.x,
    viewW,
    viewH,
  });
});

const toolbarStyle = computed(() => {
  const pos = toolbarPlacement.value;
  if (!pos) return {};
  return {
    left: `${pos.left}px`,
    top: `${pos.top}px`,
    transform: pos.anchorBottom ? "translateY(-100%)" : "none",
  };
});

const translateAnchor = computed(() => {
  const local = localSelection.value;
  const pos = toolbarPlacement.value;
  if (!local || !pos) return null;
  const d = dprOf();
  return {
    x: (local.x - monitorOrigin.value.x) / d,
    y: (local.y - monitorOrigin.value.y) / d,
    w: local.w / d,
    h: local.h / d,
    toolbarBelow: pos.placement === "below",
  };
});

const textInputStyle = computed(() => {
  const input = textInput.value;
  if (!input) return {};
  const d = dprOf();
  return {
    left: `${(input.x - monitorOrigin.value.x) / d - 5}px`,
    top: `${(input.y - monitorOrigin.value.y) / d - 3}px`,
    fontSize: `${textFontSize(width.value, d) / d}px`,
    color: color.value,
  };
});

function drawSelectionHandles(
  ctx: CanvasRenderingContext2D,
  sel: PhysRect,
  ox: number,
  oy: number,
  canvasW: number,
  canvasH: number,
  bounds: PhysRect,
  d: number,
  activeHandle: ResizeHandle | null,
): void {
  const lx = sel.x - ox;
  const ly = sel.y - oy;
  const rx = lx + sel.w;
  const by = ly + sel.h;
  const mx = lx + sel.w / 2;
  const my = ly + sel.h / 2;

  const handles: { key: ResizeHandle; hx: number; hy: number }[] = [
    { key: "nw", hx: lx, hy: ly },
    { key: "ne", hx: rx, hy: ly },
    { key: "se", hx: rx, hy: by },
    { key: "sw", hx: lx, hy: by },
  ];
  const minMidSpan = Math.round(28 * d);
  if (sel.w >= minMidSpan) {
    handles.push({ key: "n", hx: mx, hy: ly }, { key: "s", hx: mx, hy: by });
  }
  if (sel.h >= minMidSpan) {
    handles.push({ key: "w", hx: lx, hy: my }, { key: "e", hx: rx, hy: my });
  }

  const baseSize = Math.max(6, Math.round(7 * d));
  const activeSize = Math.max(8, Math.round(9 * d));
  const radius = Math.max(1, Math.round(1.5 * d));
  const strokeWidth = Math.max(1.5, Math.round(1.5 * d));

  // 仅当边贴紧虚拟桌面外边界时把控制点略向内移半格；跨屏接缝处不内移。
  const flushLeft = Math.abs(sel.x - bounds.x) < 1;
  const flushRight = Math.abs(sel.x + sel.w - (bounds.x + bounds.w)) < 1;
  const flushTop = Math.abs(sel.y - bounds.y) < 1;
  const flushBottom = Math.abs(sel.y + sel.h - (bounds.y + bounds.h)) < 1;

  ctx.save();
  ctx.lineWidth = strokeWidth;
  for (const { key, hx, hy } of handles) {
    const isActive = key === activeHandle;
    const size = isActive ? activeSize : baseSize;
    const half = size / 2;

    let cx = hx;
    if (key.includes("w") && flushLeft) cx = hx + half;
    else if (key.includes("e") && flushRight) cx = hx - half;

    let cy = hy;
    if (key.includes("n") && flushTop) cy = hy + half;
    else if (key.includes("s") && flushBottom) cy = hy - half;

    if (cx < -half || cx > canvasW + half || cy < -half || cy > canvasH + half) continue;

    ctx.beginPath();
    ctx.roundRect(cx - half, cy - half, size, size, radius);
    if (isActive) {
      ctx.fillStyle = "#2F80ED";
      ctx.strokeStyle = "#FFFFFF";
    } else {
      ctx.fillStyle = "#FFFFFF";
      ctx.strokeStyle = "#2F80ED";
    }
    ctx.fill();
    ctx.stroke();
  }
  ctx.restore();
}

function redraw(): void {
  const canvas = canvasEl.value;
  const ctx = canvas?.getContext("2d");
  if (!canvas || !ctx) return;
  const sel = selection.value;
  const activeRect = sel ?? hoverRect.value;
  const activeLocal = activeLocalRect.value;
  if (!activeRect || !activeLocal) {
    // 当前屏未被选区或悬停窗口覆盖时不分配全屏 2D 画布，仅靠 CSS dim-idle 遮罩显示暗底。
    if (canvas.width !== 0 || canvas.height !== 0) {
      canvas.width = 0;
      canvas.height = 0;
    }
    return;
  }
  const { width: w, height: h } = phys.value;
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
  ctx.clearRect(0, 0, w, h);

  const ox = monitorOrigin.value.x;
  const oy = monitorOrigin.value.y;
  const lx = activeRect.x - ox;
  const ly = activeRect.y - oy;

  ctx.save();
  ctx.beginPath();
  ctx.rect(0, 0, w, h);
  ctx.rect(lx, ly, activeRect.w, activeRect.h);
  ctx.fillStyle = "rgba(0, 0, 0, 0.35)";
  ctx.fill("evenodd");
  ctx.restore();

  if (sel) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(lx, ly, sel.w, sel.h);
    ctx.clip();
    ctx.translate(-ox, -oy);
    drawStrokes(ctx, strokes.value, frozenCanvasEl.value, monitorOrigin.value);
    ctx.restore();
  }

  // 使用完整桌面矩形减去本屏原点绘制外框：落在跨屏接缝处的内部边自动位于画布外，天然无接缝线。
  ctx.save();
  ctx.strokeStyle = "#2F80ED";
  ctx.lineWidth = sel ? Math.max(1, Math.round(dprOf())) : Math.max(2, Math.round(2 * dprOf()));
  ctx.strokeRect(lx + 0.5, ly + 0.5, Math.max(0, activeRect.w - 1), Math.max(0, activeRect.h - 1));
  ctx.restore();

  if (sel && drag.value?.mode !== "select") {
    const activeHandle =
      drag.value?.mode === "resize"
        ? drag.value.handle
        : hoverHit.value && hoverHit.value !== "move"
          ? hoverHit.value
          : null;
    drawSelectionHandles(ctx, sel, ox, oy, w, h, desktopBounds.value, dprOf(), activeHandle);
  }

  const topLeftMon = monitorForPoint(activeRect.x, activeRect.y);
  const showSizeLabel = !sel
    ? true
    : topLeftMon
      ? topLeftMon.monitor === monitor
      : selectionOwner.value === monitor;
  if (!showSizeLabel) return;

  const d = dprOf();
  const text = `${Math.round(activeRect.w)} × ${Math.round(activeRect.h)}`;
  const fontSize = Math.round(13 * d);
  ctx.save();
  ctx.font = `${fontSize}px "Microsoft YaHei", sans-serif`;
  const padX = Math.round(8 * d);
  const boxW = ctx.measureText(text).width + padX * 2;
  const boxH = Math.round(fontSize * 1.7);
  const gap = Math.round(6 * d);
  const boxX = Math.max(0, Math.min(w - boxW, lx));
  const boxY = Math.max(0, ly - boxH - gap >= 0 ? ly - boxH - gap : ly + gap);
  const effectiveTheme = resolveEffectiveTheme(
    normalizeTheme(document.documentElement.dataset.theme),
    window.matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const labelBg =
    effectiveTheme === "dark" ? "rgba(20, 22, 26, 0.92)" : "rgba(255, 255, 255, 0.94)";
  const labelBorder =
    effectiveTheme === "dark" ? "rgba(255, 255, 255, 0.14)" : "rgba(15, 23, 42, 0.16)";
  const labelFg = effectiveTheme === "dark" ? "#eef1f6" : "#171a1f";
  ctx.fillStyle = labelBg;
  ctx.beginPath();
  ctx.roundRect(boxX, boxY, boxW, boxH, Math.round(4 * d));
  ctx.fill();
  ctx.strokeStyle = labelBorder;
  ctx.lineWidth = Math.max(1, d);
  ctx.stroke();
  ctx.fillStyle = labelFg;
  ctx.textBaseline = "middle";
  ctx.fillText(text, boxX + padX, boxY + boxH / 2);
  ctx.restore();
}

function resetOcr(): void {
  ocrLines.value = [];
  translation.value = null;
  translateOpen.value = false;
}

function cancelScheduledSync(): void {
  if (syncRaf !== 0) {
    cancelAnimationFrame(syncRaf);
    syncRaf = 0;
  }
  pendingSync = null;
}

function scheduleSyncSelection(
  rect: PhysRect | null,
  dragging: boolean,
  syncStrokes?: Stroke[],
): void {
  if (monitors.value.length <= 1 || lastSeq === 0) return;
  pendingSync = {
    seq: lastSeq,
    owner: monitor,
    rect,
    dragging,
    ...(syncStrokes !== undefined ? { strokes: syncStrokes } : {}),
  };
  if (syncRaf !== 0) return;
  syncRaf = requestAnimationFrame(() => {
    syncRaf = 0;
    const next = pendingSync;
    pendingSync = null;
    if (next) void api.syncCaptureSelection(next);
  });
}

function flushSyncSelection(
  rect: PhysRect | null,
  dragging: boolean,
  syncStrokes?: Stroke[],
): void {
  cancelScheduledSync();
  if (monitors.value.length <= 1 || lastSeq === 0) return;
  void api.syncCaptureSelection({
    seq: lastSeq,
    owner: monitor,
    rect,
    dragging,
    ...(syncStrokes !== undefined ? { strokes: syncStrokes } : {}),
  });
}

function toPhysical(event: PointerEvent): { x: number; y: number } {
  const d = window.devicePixelRatio || 1;
  dpr.value = d;
  return {
    x: monitorOrigin.value.x + event.clientX * d,
    y: monitorOrigin.value.y + event.clientY * d,
  };
}

function capturePointer(pointerId: number): void {
  try {
    canvasEl.value?.setPointerCapture(pointerId);
  } catch {
    // 忽略合成事件无有效 pointerId 的情况
  }
}

function releasePointer(pointerId: number): void {
  try {
    if (canvasEl.value?.hasPointerCapture(pointerId)) {
      canvasEl.value.releasePointerCapture(pointerId);
    }
  } catch {
    // 忽略
  }
}

function hitTestOptions() {
  const d = dprOf();
  return {
    handleRadius: Math.max(7, Math.round(7 * d)),
    edgeRadius: Math.max(4, Math.round((tool.value === null ? 5 : 4) * d)),
    allowMove: tool.value === null,
  };
}

function applySelectionHover(point: { x: number; y: number }): boolean {
  const sel = selection.value;
  if (!sel || busy.value) {
    const changed = hoverHit.value !== null;
    hoverHit.value = null;
    hoverInsideSelection.value = false;
    return changed;
  }
  const nextHit = hitTestSelection(sel, point.x, point.y, hitTestOptions());
  hoverInsideSelection.value = pointInRect(sel, point.x, point.y);
  const changed = hoverHit.value !== nextHit;
  hoverHit.value = nextHit;
  return changed;
}

function updateSelectionHover(point: { x: number; y: number }): void {
  if (applySelectionHover(point)) {
    redraw();
  }
}

function onPointerDown(event: PointerEvent): void {
  if (event.button !== 0 || busy.value) return;
  const point = toPhysical(event);
  // 从按下的这一刻起，预览就定格了：撤销待办，等不再移动也不会换成别的框。
  const local: PickPoint = { x: Math.floor(point.x), y: Math.floor(point.y) };
  pointerPoint = local;
  cancelComponentPick();

  if (textInput.value) {
    event.preventDefault();
    commitText();
    return;
  }

  const sel = selection.value;
  if (sel) {
    const hit = hitTestSelection(sel, point.x, point.y, hitTestOptions());
    if (hit && hit !== "move") {
      selectionOwner.value = monitor;
      hoverHit.value = hit;
      drag.value = {
        mode: "resize",
        handle: hit,
        start: point,
        startRect: { ...sel },
        moved: false,
      };
      capturePointer(event.pointerId);
      redraw();
      return;
    }
    if (hit === "move") {
      selectionOwner.value = monitor;
      hoverHit.value = "move";
      drag.value = {
        mode: "move",
        start: point,
        startRect: { ...sel },
        moved: false,
      };
      capturePointer(event.pointerId);
      return;
    }
    const activeTool = tool.value;
    if (activeTool !== null && pointInRect(sel, point.x, point.y)) {
      selectionOwner.value = monitor;
      if (activeTool === "text") {
        // 阻止 pointerdown 后续兼容性 mousedown 默认失焦行为，防止输入框刚挂载就 blur 销毁。
        event.preventDefault();
        textInput.value = { x: point.x, y: point.y, value: "" };
        nextTick(() => textInputEl.value?.focus());
        return;
      }
      const stroke = createStroke(activeTool, color.value, width.value, point);
      drag.value = { start: point, stroke, mode: "draw" };
      strokes.value = [...strokes.value, stroke];
      redoStack.value = [];
      capturePointer(event.pointerId);
      flushSyncSelection(sel, true, strokes.value);
      return;
    }
  }

  tool.value = null;
  hoverHit.value = null;
  hoverInsideSelection.value = false;
  strokes.value = [];
  redoStack.value = [];
  resetOcr();
  const hadSelection = Boolean(selection.value);
  // 只认“此刻看到且真的包含落点”的那个框；没有就退回窗口命中，不在松开时偷换成控件。
  const visibleHover =
    hoverRect.value && pointInRectHalfOpen(hoverRect.value, local.x, local.y)
      ? hoverRect.value
      : null;
  const candidate =
    visibleHover ??
    findWindowAtPoint(windows.value, monitors.value.map(monitorRect), local.x, local.y);
  selectionOwner.value = monitor;
  selectionDragging.value = false;
  selection.value = null;
  hoverRect.value = candidate;
  drag.value = { start: point, mode: "select", candidate, moved: false };
  capturePointer(event.pointerId);
  redraw();
  if (hadSelection) {
    flushSyncSelection(null, true, []);
  }
}

function updatePicker(event: PointerEvent): void {
  if (!frozenPixels || frozenWidth <= 0 || frozenHeight <= 0) {
    picker.value = null;
    return;
  }
  const d = window.devicePixelRatio || 1;
  dpr.value = d;
  const localX = Math.floor(event.clientX * d);
  const localY = Math.floor(event.clientY * d);
  const sampled = sampleRgbaPixel(frozenPixels, frozenWidth, frozenHeight, localX, localY);
  if (!sampled) {
    picker.value = null;
    return;
  }
  picker.value = {
    localX,
    localY,
    clientX: event.clientX,
    clientY: event.clientY,
    color: sampled,
  };
}

function cycleColorFormat(): void {
  const next = nextColorFormat(colorFormat.value);
  colorFormat.value = next;
  try {
    localStorage.setItem(COLOR_FORMAT_STORAGE_KEY, next);
  } catch {
    // 忽略存储权限异常
  }
}

function onStorageChange(event: StorageEvent): void {
  if (event.key === COLOR_FORMAT_STORAGE_KEY) {
    colorFormat.value = normalizeColorFormat(event.newValue);
  }
}

function onPointerMove(event: PointerEvent): void {
  const point = toPhysical(event);
  const current = drag.value;
  if (!current) {
    if (!selection.value && !busy.value) {
      updatePicker(event);
      if (revealed.value && !document.hasFocus()) {
        void getCurrentWebviewWindow()
          .setFocus()
          .catch(() => {});
      }
      const local: PickPoint = { x: Math.floor(point.x), y: Math.floor(point.y) };
      // 兜底框与控件框都按当前指针重落：查询在飞时也不留不含指针的旧框。
      applyHoverRect(local);
      scheduleComponentPick(local);
    } else if (selection.value && !busy.value) {
      updateSelectionHover(point);
    }
    return;
  }

  if (current.mode === "select") {
    updatePicker(event);
    if (!current.moved) {
      const threshold = Math.max(4, 4 * dprOf());
      if (
        Math.abs(point.x - current.start.x) < threshold &&
        Math.abs(point.y - current.start.y) < threshold
      ) {
        return;
      }
      current.moved = true;
      hoverRect.value = null;
      selectionOwner.value = monitor;
      selectionDragging.value = true;
    }
    selection.value = normalizeRect(current.start.x, current.start.y, point.x, point.y);
    redraw();
    scheduleSyncSelection(selection.value, true);
  } else if (current.mode === "resize") {
    const dx = point.x - current.start.x;
    const dy = point.y - current.start.y;
    if (!current.moved) {
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
      current.moved = true;
      selectionDragging.value = true;
      resetOcr();
    }
    updatePicker(event);
    selection.value = resizeRect(current.startRect, current.handle, dx, dy, desktopBounds.value);
    redraw();
    scheduleSyncSelection(selection.value, true);
  } else if (current.mode === "move") {
    const dx = point.x - current.start.x;
    const dy = point.y - current.start.y;
    if (!current.moved) {
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
      current.moved = true;
      selectionDragging.value = true;
      resetOcr();
    }
    selection.value = moveRect(current.startRect, dx, dy, desktopBounds.value);
    redraw();
    scheduleSyncSelection(selection.value, true);
  } else if (current.mode === "draw") {
    if (current.stroke.tool === "pen") current.stroke.points.push(point);
    else current.stroke.points[1] = point;
    redraw();
    scheduleSyncSelection(selection.value, true, strokes.value);
  }
}

function onPointerLeave(): void {
  if (!drag.value) {
    picker.value = null;
    cancelComponentPick();
    pointerPoint = null;
    hoverInsideSelection.value = false;
    if (hoverHit.value !== null) {
      hoverHit.value = null;
      if (selection.value) redraw();
    }
    if (!selection.value && hoverRect.value !== null) {
      hoverRect.value = null;
      redraw();
    }
  }
}

/** 滚轮只在控件链上切层级：水平滚动、Ctrl+滚轮和标注态一律不接管。 */
function onWheel(event: WheelEvent): void {
  if (!revealed.value || selection.value || drag.value || busy.value || textInput.value) return;
  if (event.ctrlKey || Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
  // 决定接管后就吞掉事件：零碎像素的累积事件也要挡住，否则遮罩会漏出 WebView 的默认滚动。
  event.preventDefault();
  const rect = componentPicker.wheelEvent(event.deltaY, event.deltaMode);
  if (!rect) return;
  // 指针刚离开控件、细化查询还没回来时，链上层的框可能已经不含指针：退回兜底而不是显示旧框。
  if (pointerPoint && pointInRectHalfOpen(rect, pointerPoint.x, pointerPoint.y)) {
    if (!sameRect(rect, hoverRect.value)) {
      hoverRect.value = rect;
      redraw();
    }
    return;
  }
  if (pointerPoint) applyHoverRect(pointerPoint);
}

function onPointerUp(event?: PointerEvent): void {
  if (event) releasePointer(event.pointerId);
  const current = drag.value;
  drag.value = null;
  if (!current) return;

  if (current.mode === "select") {
    if (!current.moved && current.candidate) {
      const clamped = clampRectBounds(current.candidate, desktopBounds.value);
      selection.value = clamped.w >= 3 && clamped.h >= 3 ? clamped : null;
      selectionOwner.value = monitor;
    } else if (current.moved) {
      const sel = selection.value;
      const clamped = sel ? clampRectBounds(sel, desktopBounds.value) : null;
      if (!clamped || clamped.w < 3 || clamped.h < 3) {
        selection.value = null;
      } else {
        selection.value = clamped;
      }
    } else {
      selection.value = null;
    }
    if (selection.value) {
      picker.value = null;
      if (event) applySelectionHover(toPhysical(event));
    }
    hoverRect.value = null;
    selectionDragging.value = false;
  } else if (current.mode === "resize") {
    picker.value = null;
    selectionDragging.value = false;
    if (event && selection.value) {
      applySelectionHover(toPhysical(event));
    } else {
      hoverHit.value = null;
      hoverInsideSelection.value = false;
    }
  } else if (current.mode === "move") {
    selectionDragging.value = false;
    if (event && selection.value) {
      applySelectionHover(toPhysical(event));
    } else {
      hoverHit.value = null;
      hoverInsideSelection.value = false;
    }
  } else if (current.mode === "draw") {
    if (current.stroke.tool !== "pen") {
      const first = current.stroke.points[0];
      const last = current.stroke.points[current.stroke.points.length - 1];
      if (first && last && Math.abs(first.x - last.x) < 2 && Math.abs(first.y - last.y) < 2) {
        strokes.value = strokes.value.slice(0, -1);
      }
    }
    selectionDragging.value = false;
  }
  redraw();
  flushSyncSelection(selection.value, false, strokes.value);
}

function commitText(): void {
  const input = textInput.value;
  textInput.value = null;
  if (!input || !input.value.trim()) return;
  strokes.value = [
    ...strokes.value,
    {
      tool: "text",
      color: color.value,
      width: width.value,
      points: [{ x: input.x, y: input.y }],
      text: input.value,
      fontSize: textFontSize(width.value, dprOf()),
    },
  ];
  redoStack.value = [];
  redraw();
  flushSyncSelection(selection.value, false, strokes.value);
}

function undo(): void {
  const last = strokes.value.pop();
  if (!last) return;
  redoStack.value.push(last);
  redraw();
  flushSyncSelection(selection.value, false, strokes.value);
}

function redo(): void {
  const next = redoStack.value.pop();
  if (!next) return;
  strokes.value.push(next);
  redraw();
  flushSyncSelection(selection.value, false, strokes.value);
}

function isCrossMonitor(rect: PhysRect): boolean {
  let hitCount = 0;
  for (const m of monitors.value) {
    if (intersectRect(rect, monitorRect(m)) !== null) {
      hitCount += 1;
      if (hitCount > 1) return true;
    }
  }
  return false;
}

function isWithinLocalMonitor(rect: PhysRect): boolean {
  const local = localMonitorRect.value;
  return (
    rect.x >= local.x &&
    rect.y >= local.y &&
    rect.x + rect.w <= local.x + local.w &&
    rect.y + rect.h <= local.y + local.h
  );
}

/** 把选区与标注压平成 PNG base64；跨屏时仅绘制透明标注层，由 Rust 无损拼接原图后叠加。 */
function flatten(rect: PhysRect, overlayOnly: boolean): string {
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(rect.w));
  canvas.height = Math.max(1, Math.round(rect.h));
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("无法创建离屏画布");
  ctx.translate(-rect.x, -rect.y);
  const frozen = frozenCanvasEl.value;
  if (!overlayOnly && frozen && frozen.width > 0 && frozen.height > 0) {
    ctx.drawImage(frozen, monitorOrigin.value.x, monitorOrigin.value.y);
    drawStrokes(ctx, strokes.value, frozen, monitorOrigin.value);
  } else {
    drawStrokes(ctx, strokes.value, null);
  }
  return canvas.toDataURL("image/png");
}

async function finish(action: CaptureAction): Promise<void> {
  const sel = selection.value;
  if (!sel || busy.value) return;
  busy.value = true;
  try {
    let savePath: string | undefined;
    if (action === "save") {
      const picked = await save({
        defaultPath: `${screenshotFileName()}.png`,
        filters: [{ name: "PNG 图片", extensions: ["png"] }],
      });
      if (!picked) return;
      savePath = picked;
    }
    const hasStrokes = strokes.value.length > 0;
    const overlayOnly = hasStrokes && (isCrossMonitor(sel) || !isWithinLocalMonitor(sel));
    const png = hasStrokes ? flatten(sel, overlayOnly) : "";
    await api.finishCapture(sel, png, overlayOnly, action, savePath);
    if (savePath) toast(`已保存：${savePath}`, "success");
  } catch (error) {
    toastError(error, "截图处理失败");
  } finally {
    busy.value = false;
  }
}

async function runOcr(): Promise<OcrLine[]> {
  const sel = selection.value;
  if (!sel) return [];
  if (ocrLines.value.length > 0) return ocrLines.value;
  if (ocrBusy.value) return [];
  ocrBusy.value = true;
  try {
    // 只有引擎尚未就绪（首次含模型下载）才提示，避免每次点 OCR 都弹「下载模型」。
    // 探测失败（旧构建没这个命令）按「已就绪」处理，不能让 ocrBusy 卡住。
    const ready = await api.ocrReady().catch(() => true);
    if (!ready) toast("正在加载 OCR 模型（约 21MB），请稍候…", "info", 4200);
    const result = await api.ocrRegion(sel);
    ocrLines.value = result.lines;
    ocrVisible.value = true;
    if (result.lines.length === 0) toast("未识别到文字", "info");
    return result.lines;
  } catch (error) {
    toastError(error, "OCR 识别失败");
    return [];
  } finally {
    ocrBusy.value = false;
  }
}

async function runTranslate(): Promise<void> {
  if (translating.value || ocrBusy.value) return;
  const lines = await runOcr();
  if (lines.length === 0) return;
  translating.value = true;
  try {
    const text = lines.map((line) => line.text).join("\n");
    translation.value = await api.translateText(text);
    translateOpen.value = true;
  } catch (error) {
    toastError(error, "翻译失败");
  } finally {
    translating.value = false;
  }
}

async function copyAllText(): Promise<void> {
  const text = ocrLines.value.map((line) => line.text).join("\n");
  try {
    await api.copyText(text);
    toast("已复制全部文本", "success");
  } catch (error) {
    toastError(error, "复制失败");
  }
}

async function ocrAndCopy(): Promise<void> {
  const sel = selection.value;
  if (!sel || busy.value || ocrBusy.value) return;
  busy.value = true;
  try {
    if (ocrLines.value.length > 0) {
      await api.copyText(ocrLines.value.map((line) => line.text).join("\n"));
      await api.cancelCapture();
      return;
    }
    await api.ocrCopyRegion(sel);
  } catch (error) {
    toastError(error, "复制失败");
  } finally {
    busy.value = false;
  }
}

async function cancel(): Promise<void> {
  try {
    await api.cancelCapture();
  } catch (error) {
    toastError(error, "取消失败");
  }
}

async function copyPickedColor(): Promise<void> {
  const current = picker.value;
  if (!current || busy.value) return;
  busy.value = true;
  try {
    await api.copyText(formatColor(current.color, colorFormat.value));
    await api.cancelCapture();
  } catch (error) {
    toastError(error, "复制颜色失败");
  } finally {
    busy.value = false;
  }
}

function onTextKeyDown(event: KeyboardEvent): void {
  event.stopPropagation();
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter") {
    event.preventDefault();
    commitText();
  } else if (event.key === "Escape") {
    event.preventDefault();
    textInput.value = null;
  }
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.isComposing || event.keyCode === 229) return;
  const hk = hotkeys.value;
  if (textInput.value) {
    if (event.key === "Escape") {
      event.preventDefault();
      textInput.value = null;
    }
    return;
  }
  if (matchesShortcut(event, hk.cancel)) {
    event.preventDefault();
    void cancel();
    return;
  }
  if (matchesShortcut(event, hk.ocrCopy)) {
    event.preventDefault();
    void ocrAndCopy();
    return;
  }
  if (matchesShortcut(event, hk.save)) {
    event.preventDefault();
    if (selection.value) void finish("save");
    return;
  }
  if (matchesShortcut(event, hk.copy)) {
    if (isCtrlCShortcut(hk.copy) && window.getSelection()?.toString()) return;
    event.preventDefault();
    if (selection.value) void finish("copy");
    return;
  }
  if (matchesShortcut(event, hk.pin)) {
    event.preventDefault();
    if (selection.value) void finish("pin");
    return;
  }
  if (matchesShortcut(event, hk.undo)) {
    event.preventDefault();
    undo();
    return;
  }
  if (matchesShortcut(event, hk.redo)) {
    event.preventDefault();
    redo();
    return;
  }
  if (showColorLoupe.value && picker.value) {
    if (
      event.key === "Alt" &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey &&
      !event.repeat
    ) {
      event.preventDefault();
      cycleColorFormat();
      return;
    }
    if (
      !event.ctrlKey &&
      !event.metaKey &&
      !event.shiftKey &&
      !event.altKey &&
      (event.code === "KeyC" || event.key.toLowerCase() === "c")
    ) {
      event.preventDefault();
      void copyPickedColor();
      return;
    }
  }
  if (
    selection.value &&
    !drag.value &&
    !busy.value &&
    !event.ctrlKey &&
    !event.metaKey &&
    !event.altKey &&
    (event.key === "ArrowUp" ||
      event.key === "ArrowDown" ||
      event.key === "ArrowLeft" ||
      event.key === "ArrowRight")
  ) {
    event.preventDefault();
    const step = event.shiftKey ? 10 : 1;
    const dx = event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0;
    const dy = event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0;
    const next = moveRect(selection.value, dx, dy, desktopBounds.value);
    if (!sameRect(next, selection.value)) {
      selectionOwner.value = monitor;
      selection.value = next;
      resetOcr();
      redraw();
      flushSyncSelection(next, false, strokes.value);
    }
    return;
  }
  // 常用默认兼容键：未绑定给其它动作时保留 Enter 复制与 Ctrl+Shift+Z 重做。
  if (
    event.key === "Enter" &&
    !event.ctrlKey &&
    !event.metaKey &&
    !event.shiftKey &&
    !event.altKey
  ) {
    event.preventDefault();
    if (selection.value) void finish("copy");
    return;
  }
  const withCtrl = event.ctrlKey || event.metaKey;
  if (withCtrl && event.shiftKey && !event.altKey && event.key.toLowerCase() === "z") {
    event.preventDefault();
    redo();
  }
}

function waitPaintCommit(): Promise<void> {
  return new Promise<void>((resolve) => {
    requestAnimationFrame(() => {
      setTimeout(resolve, 0);
    });
  });
}

const profileCapture = import.meta.env.VITE_CAPTURE_PROFILE === "1";
function epochMs() {
  return performance.timeOrigin + performance.now();
}
let pendingProfile:
  | { seq: number; start: number; raw?: number; drawn?: number; paint?: number }
  | undefined;

/** 新会话开始：在透明活跃态并行拉取原始 RGBA 像素并等 GPU 纹理提交，再回报就绪同帧揭示。 */
async function beginSession(start: CaptureStart): Promise<void> {
  // 连按热键会并发多轮抓屏：迟到的旧会话直接忽略，避免覆盖正在进行的新会话。
  if (start.seq < lastSeq) return;
  lastSeq = start.seq;
  // 新会话：旧会话的控件链、待办和在途回复全部作废。
  cancelComponentPick();
  componentPicker.reset(start.seq);
  pointerPoint = null;
  const profile = profileCapture
    ? (pendingProfile = { seq: start.seq, start: epochMs() } as NonNullable<typeof pendingProfile>)
    : undefined;
  cancelScheduledSync();
  frozenPixels = null;
  frozenWidth = 0;
  frozenHeight = 0;
  picker.value = null;
  const expectedBytes = start.width * start.height * 4;
  let rawPromise = api.getCaptureRaw(monitor, start.seq, expectedBytes);
  if (profile) {
    rawPromise = rawPromise.then((buffer) => {
      profile.raw = epochMs();
      return buffer;
    });
  }
  revealed.value = false;
  overlayEl.value?.classList.remove("revealed");
  selection.value = null;
  hoverRect.value = null;
  selectionOwner.value = monitor;
  selectionDragging.value = false;
  tool.value = null;
  hoverHit.value = null;
  hoverInsideSelection.value = false;
  strokes.value = [];
  redoStack.value = [];
  drag.value = null;
  textInput.value = null;
  busy.value = false;
  resetOcr();
  phys.value = { width: start.width, height: start.height };
  monitorOrigin.value = { x: start.originX, y: start.originY };
  monitors.value = start.monitors;
  windows.value = start.windows ?? [];
  dpr.value = window.devicePixelRatio || start.scale || 1;
  try {
    const [buffer] = await Promise.all([rawPromise, nextTick()]);
    if (start.seq !== lastSeq) return;
    const frozen = frozenCanvasEl.value;
    const fctx = frozen?.getContext("2d", { alpha: false });
    if (frozen && fctx && buffer.byteLength === expectedBytes) {
      if (frozen.width !== start.width || frozen.height !== start.height) {
        frozen.width = start.width;
        frozen.height = start.height;
      }
      const pixels = new Uint8ClampedArray(buffer);
      frozenPixels = pixels;
      frozenWidth = start.width;
      frozenHeight = start.height;
      const imageData = new ImageData(pixels, start.width, start.height);
      fctx.putImageData(imageData, 0, 0);
    }
    redraw();
    if (profile) profile.drawn = epochMs();
    await waitPaintCommit();
    if (start.seq !== lastSeq) return;
    if (profile) profile.paint = epochMs();
    await api.overlayReady(label, start.seq);
  } catch (error) {
    if (start.seq === lastSeq) {
      // 遮罩没揭示时 toast 随 .overlay 一起不可见，控制台留一份便于排查。
      console.error("显示截图遮罩失败", error);
      toastError(error, "显示截图遮罩失败");
    }
  }
}

/** 遮罩隐藏后释放标注画布内存，但保留 frozenCanvasEl GPU 纹理常驻复用。 */
function releaseMemory(clearSeq: number): void {
  if (clearSeq < lastSeq) return;
  cancelScheduledSync();
  cancelComponentPick();
  pointerPoint = null;
  frozenPixels = null;
  frozenWidth = 0;
  frozenHeight = 0;
  picker.value = null;
  revealed.value = false;
  overlayEl.value?.classList.remove("revealed");
  selection.value = null;
  hoverRect.value = null;
  windows.value = [];
  selectionOwner.value = monitor;
  selectionDragging.value = false;
  tool.value = null;
  hoverHit.value = null;
  hoverInsideSelection.value = false;
  strokes.value = [];
  redoStack.value = [];
  drag.value = null;
  textInput.value = null;
  busy.value = false;
  resetOcr();
  const canvas = canvasEl.value;
  if (canvas) {
    canvas.width = 0;
    canvas.height = 0;
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("storage", onStorageChange);
  void loadHotkeysFromStore().then((loaded) => {
    hotkeys.value = loaded;
  });
  const unlistenHotkeys = await listen<HotkeySettings>("hotkeys-updated", (event) => {
    hotkeys.value = event.payload;
  });
  // 遮罩窗口常驻：Rust 唤醒合成器并派发 capture-start，前端完成 GPU 提交后由 capture-reveal 同帧揭示。
  // 必须用 WebviewWindow 级监听：全局 listen 会收到发给其它窗口的事件（多屏串图），
  // 而 Window 级监听注册的是另一种 target，收不到 Rust 发给 webview_window 的事件。
  const current = getCurrentWebviewWindow();
  const unlistenStart = await current.listen<CaptureStart>("capture-start", (event) => {
    void beginSession(event.payload);
  });
  const unlistenReveal = await current.listen<CaptureReveal>("capture-reveal", (event) => {
    if (event.payload.seq === lastSeq) {
      revealed.value = true;
      overlayEl.value?.classList.add("revealed");
      if (profileCapture && pendingProfile?.seq === event.payload.seq) {
        performance.mark("capture-profile", {
          detail: { ...pendingProfile, monitor, label, reveal: epochMs() },
        });
        pendingProfile = undefined;
      }
    }
  });
  const unlistenSelection = await current.listen<CaptureSelectionSync>(
    "capture-selection",
    (event) => {
      const payload = event.payload;
      if (payload.seq !== lastSeq || payload.owner === monitor) return;
      // 别的屏已经有选区或正在拖动：本屏的悬停与控件链都失去意义。
      cancelComponentPick();
      pointerPoint = null;
      if (selectionOwner.value !== payload.owner || payload.dragging) {
        textInput.value = null;
        resetOcr();
      }
      selectionOwner.value = payload.owner;
      selectionDragging.value = payload.dragging;
      selection.value = payload.rect;
      hoverHit.value = null;
      hoverInsideSelection.value = false;
      if (payload.rect || payload.dragging) {
        hoverRect.value = null;
        picker.value = null;
      }
      if (Array.isArray(payload.strokes)) {
        strokes.value = payload.strokes as Stroke[];
        redoStack.value = [];
      }
      redraw();
    },
  );
  const unlistenClear = await current.listen<CaptureClear>("capture-clear", (event) => {
    releaseMemory(event.payload.seq);
    // 只改 DOM 不等于桌面已合成，两次 rAF 也只买到「渲染机会」，不是上屏证明。
    // 拿不到这两次回调就干脆不回报：后端保留 stale，下一轮继续走隐藏 + 沉降。
    // 宁可慢一次，也不能用定时器替合成器担保。
    const blankSeq = event.payload.seq;
    let reported = false;
    const reportBlank = (): void => {
      if (reported) return;
      reported = true;
      void api.overlayBlanked(blankSeq, label);
    };
    requestAnimationFrame(() => requestAnimationFrame(reportBlank));
  });
  unlisten = () => {
    unlistenHotkeys();
    unlistenStart();
    unlistenReveal();
    unlistenSelection();
    unlistenClear();
  };
  try {
    // 窗口被重建（显示器变更）时直接拉取本屏活跃会话元数据并初始化。
    await beginSession(await api.getCaptureMeta(monitor));
  } catch {
    // 静默：等待下一次 start_capture 派发。
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  window.removeEventListener("storage", onStorageChange);
  cancelScheduledSync();
  cancelComponentPick();
  unlisten?.();
});
</script>

<template>
  <div ref="overlayEl" class="overlay" :class="{ revealed }" @contextmenu.prevent="cancel">
    <canvas ref="frozenCanvasEl" class="frozen" :style="imageStyle" />
    <div v-if="!activeLocalRect" class="dim-idle" />
    <canvas
      ref="canvasEl"
      class="layer"
      :style="canvasStyle"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerleave="onPointerLeave"
      @pointerup="onPointerUp"
      @pointercancel="onPointerUp"
      @wheel="onWheel"
    />

    <OcrTextLayer
      v-if="ocrOrigin && ocrLines.length > 0 && ocrVisible"
      :lines="ocrLines"
      :origin="ocrOrigin"
      :dpr="dpr"
    />

    <input
      v-if="textInput"
      ref="textInputEl"
      v-model="textInput.value"
      class="text-input"
      :style="textInputStyle"
      placeholder="输入文字，Enter 确认"
      spellcheck="false"
      @keydown="onTextKeyDown"
      @blur="commitText"
    />

    <div
      v-if="showToolbar"
      class="toolbar-wrap"
      :class="{ dragging: drag !== null }"
      :style="toolbarStyle"
    >
      <ToolBar
        :tool="tool"
        :color="color"
        :width="width"
        :can-undo="strokes.length > 0"
        :can-redo="redoStack.length > 0"
        :ocr-busy="ocrBusy"
        :ocr-visible="ocrVisible"
        :has-ocr="ocrLines.length > 0"
        :translating="translating"
        :busy="busy"
        :hotkeys="hotkeys"
        @pick-tool="pickTool"
        @pick-color="color = $event"
        @pick-width="width = $event"
        @toggle-ocr-visible="ocrVisible = !ocrVisible"
        @undo="undo"
        @redo="redo"
        @ocr="runOcr"
        @translate="runTranslate"
        @copy-text="copyAllText"
        @pin="finish('pin')"
        @save="finish('save')"
        @copy="finish('copy')"
        @cancel="cancel"
      />
      <div class="hint">
        拖动边框/选区调整 · 方向键微调 · {{ hotkeys.copy }} / Enter 复制 ·
        {{ hotkeys.save }} 保存 · {{ hotkeys.pin }} 贴图 · {{ hotkeys.ocrCopy }} OCR复制 ·
        {{ hotkeys.undo }} 撤销 · {{ hotkeys.cancel }} 取消
      </div>
    </div>

    <TranslatePanel
      v-if="translateOpen && translation"
      :result="translation"
      :loading="translating"
      :anchor="translateAnchor"
      @close="translateOpen = false"
    />

    <ColorLoupe
      v-if="showColorLoupe && picker"
      :source="frozenCanvasEl"
      :local-x="picker.localX"
      :local-y="picker.localY"
      :client-x="picker.clientX"
      :client-y="picker.clientY"
      :color="picker.color"
      :format="colorFormat"
      :view-w="loupeViewSize.width"
      :view-h="loupeViewSize.height"
      :dpr="dpr"
    />

    <!-- toast 放在遮罩内部：常驻模式下窗口不会随截图结束而隐藏，
         挂在 App 层的话提示会浮在桌面上，还会被下一次抓屏烧进截图。 -->
    <ToastHost />
  </div>
</template>

<style scoped>
.overlay {
  position: fixed;
  inset: 0;
  cursor: crosshair;
  opacity: 0;
  will-change: opacity;
}

.overlay.revealed {
  opacity: 1;
}

.frozen {
  position: absolute;
  left: 0;
  top: 0;
  display: block;
  user-select: none;
  pointer-events: none;
}

.dim-idle {
  position: absolute;
  inset: 0;
  background: rgba(0, 0, 0, 0.35);
  pointer-events: none;
}

.layer {
  position: absolute;
  left: 0;
  top: 0;
  display: block;
  touch-action: none;
}

.text-input {
  position: absolute;
  z-index: 12;
  min-width: 120px;
  background: var(--surface-float);
  border: 1px dashed currentColor;
  border-radius: 4px;
  padding: 2px 4px;
  line-height: 1;
  outline: none;
  font-family: inherit;
  user-select: text;
  -webkit-user-select: text;
}

.toolbar-wrap {
  position: absolute;
  z-index: 10;
}

.toolbar-wrap.dragging {
  pointer-events: none;
}

.hint {
  margin-top: 5px;
  font-size: 11px;
  color: rgba(238, 241, 246, 0.68);
  text-shadow: 0 1px 3px rgba(0, 0, 0, 0.8);
  white-space: nowrap;
}
</style>
