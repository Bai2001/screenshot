import { normalizeRect, type PhysRect } from "./geometry";

export type Tool = "rect" | "ellipse" | "arrow" | "pen" | "text" | "mosaic";

export interface Point {
  x: number;
  y: number;
}

/** 一笔标注。坐标一律是显示器内物理像素（绝对坐标，非选区相对）。 */
export interface Stroke {
  tool: Tool;
  color: string;
  /** 线宽，物理像素。 */
  width: number;
  /** pen：全部采样点；rect/ellipse/mosaic/arrow：起点与终点。 */
  points: Point[];
  text?: string;
  fontSize?: number;
}

export const COLOR_PRESETS = ["#FF3B30", "#FFCC00", "#2F80ED", "#34C759", "#111111", "#FFFFFF"];

export const WIDTH_PRESETS = [2, 4, 6];

export const TOOL_PRESETS: { value: Tool; label: string }[] = [
  { value: "rect", label: "矩形" },
  { value: "ellipse", label: "椭圆" },
  { value: "arrow", label: "箭头" },
  { value: "pen", label: "画笔" },
  { value: "text", label: "文字" },
  { value: "mosaic", label: "马赛克" },
];

const FONT_STACK = '"Microsoft YaHei", "PingFang SC", "Noto Sans SC", sans-serif';
let mosaicCanvas: HTMLCanvasElement | null = null;

/** 文字标注字号（物理像素），保证小线宽/高 DPI 下也有可读下限。 */
export function textFontSize(strokeWidth: number, dpr = 1): number {
  const scale = dpr > 0 ? dpr : 1;
  return Math.round(Math.max(12 * scale, strokeWidth * 6));
}

/** 马赛克块尺寸（物理像素），随线宽档位调节颗粒大小。 */
export function mosaicBlockSize(strokeWidth: number): number {
  return Math.max(8, Math.round(strokeWidth * 4));
}

export function createStroke(tool: Tool, color: string, width: number, start: Point): Stroke {
  return {
    tool,
    color,
    width,
    points: [start, start],
  };
}

export function strokeBounds(stroke: Stroke): PhysRect {
  const first = stroke.points[0] ?? { x: 0, y: 0 };
  const last = stroke.points[stroke.points.length - 1] ?? first;
  return normalizeRect(first.x, first.y, last.x, last.y);
}

function drawMosaic(
  ctx: CanvasRenderingContext2D,
  stroke: Stroke,
  source: CanvasImageSource | null | undefined,
  sourceOffset: Point = { x: 0, y: 0 },
): void {
  const rect = strokeBounds(stroke);
  const w = Math.max(1, Math.round(rect.w));
  const h = Math.max(1, Math.round(rect.h));
  if (!source) {
    ctx.globalAlpha = 0.55;
    ctx.fillStyle = "#808080";
    ctx.fillRect(rect.x, rect.y, w, h);
    ctx.globalAlpha = 1;
    return;
  }
  const block = mosaicBlockSize(stroke.width);
  const smallW = Math.max(1, Math.round(w / block));
  const smallH = Math.max(1, Math.round(h / block));
  if (!mosaicCanvas) mosaicCanvas = document.createElement("canvas");
  const small = mosaicCanvas;
  small.width = smallW;
  small.height = smallH;
  const smallCtx = small.getContext("2d");
  if (!smallCtx) return;
  smallCtx.imageSmoothingEnabled = true;
  smallCtx.drawImage(
    source,
    rect.x - sourceOffset.x,
    rect.y - sourceOffset.y,
    w,
    h,
    0,
    0,
    smallW,
    smallH,
  );
  const previous = ctx.imageSmoothingEnabled;
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(small, 0, 0, smallW, smallH, rect.x, rect.y, w, h);
  ctx.imageSmoothingEnabled = previous;
}

/** 生成单一闭合箭头多边形顶点（箭杆严格终止于三角底边，避免杆体穿出三角形）。 */
export function arrowPolygon(from: Point, to: Point, width: number): Point[] | null {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const length = Math.hypot(dx, dy);
  if (length < 0.001) return null;

  const ux = dx / length;
  const uy = dy / length;
  const px = -uy;
  const py = ux;

  const safeWidth = Math.max(1, width);
  const headAngle = Math.PI / 7;
  const headSide = Math.max(12, safeWidth * 5);
  const fullHeadLen = headSide * Math.cos(headAngle);
  const fullHeadHalfW = headSide * Math.sin(headAngle);

  if (length <= fullHeadLen) {
    const headHalfW = length * Math.tan(headAngle);
    return [
      to,
      { x: from.x + px * headHalfW, y: from.y + py * headHalfW },
      { x: from.x - px * headHalfW, y: from.y - py * headHalfW },
    ];
  }

  const base = { x: to.x - ux * fullHeadLen, y: to.y - uy * fullHeadLen };
  const halfShaft = Math.min(safeWidth / 2, fullHeadHalfW * 0.5);
  return [
    to,
    { x: base.x + px * fullHeadHalfW, y: base.y + py * fullHeadHalfW },
    { x: base.x + px * halfShaft, y: base.y + py * halfShaft },
    { x: from.x + px * halfShaft, y: from.y + py * halfShaft },
    { x: from.x - px * halfShaft, y: from.y - py * halfShaft },
    { x: base.x - px * halfShaft, y: base.y - py * halfShaft },
    { x: base.x - px * fullHeadHalfW, y: base.y - py * fullHeadHalfW },
  ];
}

function drawArrow(ctx: CanvasRenderingContext2D, stroke: Stroke): void {
  const from = stroke.points[0];
  const to = stroke.points[stroke.points.length - 1];
  if (!from || !to) return;
  const polygon = arrowPolygon(from, to, stroke.width);
  if (!polygon || polygon.length === 0) return;
  ctx.beginPath();
  ctx.moveTo(polygon[0]!.x, polygon[0]!.y);
  for (let i = 1; i < polygon.length; i += 1) {
    const pt = polygon[i]!;
    ctx.lineTo(pt.x, pt.y);
  }
  ctx.closePath();
  ctx.fill();
}

function drawStroke(
  ctx: CanvasRenderingContext2D,
  stroke: Stroke,
  source?: CanvasImageSource | null,
  sourceOffset?: Point,
): void {
  ctx.save();
  ctx.lineWidth = stroke.width;
  ctx.strokeStyle = stroke.color;
  ctx.fillStyle = stroke.color;
  ctx.lineJoin = "round";
  ctx.lineCap = "round";

  switch (stroke.tool) {
    case "rect": {
      const rect = strokeBounds(stroke);
      ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
      break;
    }
    case "ellipse": {
      const rect = strokeBounds(stroke);
      ctx.beginPath();
      ctx.ellipse(
        rect.x + rect.w / 2,
        rect.y + rect.h / 2,
        Math.max(0.5, rect.w / 2),
        Math.max(0.5, rect.h / 2),
        0,
        0,
        Math.PI * 2,
      );
      ctx.stroke();
      break;
    }
    case "arrow": {
      drawArrow(ctx, stroke);
      break;
    }
    case "pen": {
      ctx.beginPath();
      stroke.points.forEach((point, index) => {
        if (index === 0) ctx.moveTo(point.x, point.y);
        else ctx.lineTo(point.x, point.y);
      });
      if (stroke.points.length === 1) {
        const only = stroke.points[0];
        if (only) ctx.lineTo(only.x + 0.5, only.y + 0.5);
      }
      ctx.stroke();
      break;
    }
    case "text": {
      const origin = stroke.points[0];
      if (!origin || !stroke.text) break;
      const size = stroke.fontSize ?? stroke.width * 6;
      ctx.font = `${size}px ${FONT_STACK}`;
      ctx.textBaseline = "top";
      ctx.fillText(stroke.text, origin.x, origin.y);
      break;
    }
    case "mosaic": {
      drawMosaic(ctx, stroke, source, sourceOffset);
      break;
    }
  }
  ctx.restore();
}

/** 全量重绘笔画；source 为冻结截图，sourceOffset 为它在画布坐标系中的左上角原点。 */
export function drawStrokes(
  ctx: CanvasRenderingContext2D,
  strokes: readonly Stroke[],
  source?: CanvasImageSource | null,
  sourceOffset?: Point,
): void {
  for (const stroke of strokes) drawStroke(ctx, stroke, source, sourceOffset);
}
