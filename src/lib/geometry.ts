export interface PhysRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** 由拖拽的两个端点得到规范化矩形（左上角 + 宽高，单位物理像素）。 */
export function normalizeRect(x1: number, y1: number, x2: number, y2: number): PhysRect {
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    w: Math.abs(x2 - x1),
    h: Math.abs(y2 - y1),
  };
}

/** 把矩形夹到指定任意边界矩形内。 */
export function clampRectBounds(rect: PhysRect, bounds: PhysRect): PhysRect {
  const minX = bounds.x;
  const minY = bounds.y;
  const maxX = bounds.x + Math.max(0, bounds.w);
  const maxY = bounds.y + Math.max(0, bounds.h);
  const left = Math.min(Math.max(minX, rect.x), maxX);
  const top = Math.min(Math.max(minY, rect.y), maxY);
  const right = Math.min(Math.max(minX, rect.x + rect.w), maxX);
  const bottom = Math.min(Math.max(minY, rect.y + rect.h), maxY);
  return {
    x: left,
    y: top,
    w: Math.max(0, right - left),
    h: Math.max(0, bottom - top),
  };
}

/** 把矩形夹到 [0, maxW] × [0, maxH] 范围内。 */
export function clampRect(rect: PhysRect, maxW: number, maxH: number): PhysRect {
  return clampRectBounds(rect, { x: 0, y: 0, w: Math.max(0, maxW), h: Math.max(0, maxH) });
}

/** 计算两个矩形的交集；无交集或退化为空时返回 null。 */
export function intersectRect(a: PhysRect, b: PhysRect): PhysRect | null {
  const left = Math.max(a.x, b.x);
  const top = Math.max(a.y, b.y);
  const right = Math.min(a.x + a.w, b.x + b.w);
  const bottom = Math.min(a.y + a.h, b.y + b.h);
  const w = right - left;
  const h = bottom - top;
  if (w <= 0 || h <= 0) return null;
  return { x: left, y: top, w, h };
}

/** 贴图缩放系数限制在 [0.1, 5]。 */
export function clampZoom(zoom: number): number {
  if (!Number.isFinite(zoom)) return 1;
  return Math.min(5, Math.max(0.1, zoom));
}

/** CSS 逻辑像素 → 物理像素。 */
export function cssToPhysical(v: number, dpr: number): number {
  const d = dpr > 0 ? dpr : 1;
  return Math.round(v * d);
}

/** 物理像素 → CSS 逻辑像素。 */
export function physicalToCss(v: number, dpr: number): number {
  const d = dpr > 0 ? dpr : 1;
  return v / d;
}

/** 点是否落在矩形内（标注命中用：右/下边界像素算在框内）。 */
export function pointInRect(rect: PhysRect, x: number, y: number): boolean {
  return x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h;
}

/**
 * 自动命中用的半开边界：右/下边界像素归相邻矩形。
 * 两块屏共享一条边时，接缝上那个像素只命中右边/下边那块，不会同时命中左边一块。
 */
export function pointInRectHalfOpen(rect: PhysRect, x: number, y: number): boolean {
  return x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h;
}

/**
 * 按 Z 序查找覆盖物理点 `(x, y)` 的顶层窗口矩形；
 * 若所有窗口均未命中（处于空白桌面），回退返回所在的显示器矩形。
 */
export function findWindowAtPoint(
  windows: readonly PhysRect[],
  monitors: readonly PhysRect[],
  x: number,
  y: number,
): PhysRect | null {
  for (const win of windows) {
    if (pointInRectHalfOpen(win, x, y)) return win;
  }
  for (const mon of monitors) {
    if (pointInRectHalfOpen(mon, x, y)) return mon;
  }
  return null;
}

export interface PanelPlacementInput {
  anchor: PhysRect;
  panelW: number;
  panelH: number;
  viewW: number;
  viewH: number;
  toolbarBelow: boolean;
  gap?: number;
  margin?: number;
  toolbarReserve?: number;
}

/** 计算悬浮面板贴近锚点选区且避开工具条与屏幕边缘的坐标（CSS 逻辑像素）。 */
export function placePanelNearAnchor(input: PanelPlacementInput): { x: number; y: number } {
  const { anchor, panelW, panelH, viewW, viewH, toolbarBelow } = input;
  const gap = input.gap ?? 12;
  const margin = input.margin ?? 12;
  const toolbarReserve = input.toolbarReserve ?? 104;

  const maxX = Math.max(margin, viewW - panelW - margin);
  const maxY = Math.max(margin, viewH - panelH - margin);
  const clampX = (x: number) => Math.max(margin, Math.min(maxX, x));
  const clampY = (y: number) => Math.max(margin, Math.min(maxY, y));

  // 1. 选区右侧（原文与译文左右对照，且完全不遮挡选区和上下方工具条）
  const rightX = anchor.x + anchor.w + gap;
  if (rightX + panelW <= viewW - margin) {
    return { x: rightX, y: clampY(anchor.y) };
  }

  // 2. 选区左侧
  const leftX = anchor.x - gap - panelW;
  if (leftX >= margin) {
    return { x: leftX, y: clampY(anchor.y) };
  }

  // 3. 选区下方（若工具条也在下方则额外下移避让）
  const belowY = anchor.y + anchor.h + gap + (toolbarBelow ? toolbarReserve : 0);
  if (belowY + panelH <= viewH - margin) {
    return { x: clampX(anchor.x), y: belowY };
  }

  // 4. 选区上方（若工具条翻到上方则额外上移避让）
  const aboveY = anchor.y - gap - (toolbarBelow ? 0 : toolbarReserve) - panelH;
  if (aboveY >= margin) {
    return { x: clampX(anchor.x), y: aboveY };
  }

  // 5. 全屏超大选区：停靠在选区右上内侧安全区
  return {
    x: clampX(anchor.x + anchor.w - panelW - margin),
    y: clampY(anchor.y + margin),
  };
}

export interface ToolbarPlacementInput {
  local: PhysRect;
  selectionStartsLeftOfView: boolean;
  viewW: number;
  viewH: number;
  estWidth?: number;
  estHeight?: number;
  gap?: number;
  margin?: number;
}

export interface ToolbarPlacement {
  left: number;
  top: number;
  anchorBottom: boolean;
  placement: "below" | "above" | "inside-bottom";
}

/**
 * 计算截图工具条在当前屏的贴边位置（CSS 逻辑像素）：
 * 下方优先 → 上方其次 → 选区底部内侧兜底（确保全屏 / 最大化窗口也不会飞出屏幕）。
 */
export function placeToolbarNearSelection(input: ToolbarPlacementInput): ToolbarPlacement {
  const { local, selectionStartsLeftOfView, viewW, viewH } = input;
  const estWidth = input.estWidth ?? Math.min(480, Math.max(240, viewW - 16));
  const estHeight = input.estHeight ?? 112;
  const gap = input.gap ?? 10;
  const margin = input.margin ?? 10;

  const localLeft = local.x;
  const localTop = local.y;
  const localRight = local.x + local.w;
  const localBottom = local.y + local.h;

  const preferredLeft =
    selectionStartsLeftOfView && localLeft === 0 && localRight - estWidth > 8
      ? localRight - estWidth
      : localLeft;
  const left = Math.max(8, Math.min(viewW - estWidth - 8, preferredLeft));

  const belowTop = localBottom + gap;
  if (belowTop + estHeight <= viewH - margin) {
    return { left, top: belowTop, anchorBottom: false, placement: "below" };
  }

  const aboveBottom = localTop - gap;
  if (aboveBottom - estHeight >= margin) {
    return { left, top: aboveBottom, anchorBottom: true, placement: "above" };
  }

  // 全屏或贴近上下边缘时，停靠在选区底部内侧安全区
  const insideBottom = Math.max(margin + estHeight, Math.min(localBottom - gap, viewH - margin));
  return { left, top: insideBottom, anchorBottom: true, placement: "inside-bottom" };
}
