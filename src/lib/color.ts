/** 拾色器支持的色值显示与复制格式。 */
export type ColorFormat = "hex" | "rgb" | "hsl";

export interface RgbColor {
  r: number;
  g: number;
  b: number;
}

export interface HslColor {
  h: number;
  s: number;
  l: number;
}

export const COLOR_FORMAT_STORAGE_KEY = "snappin:color-format";
export const LOUPE_WIDTH = 204;
export const LOUPE_HEIGHT = 188;

const FORMAT_ORDER: readonly ColorFormat[] = ["hex", "rgb", "hsl"];

function clampByte(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(255, Math.round(value)));
}

/** 将未知输入规整为合法颜色格式，无效时回退 hex。 */
export function normalizeColorFormat(value: unknown): ColorFormat {
  if (typeof value !== "string") return "hex";
  const norm = value.trim().toLowerCase();
  if (norm === "rgb" || norm === "hsl" || norm === "hex") return norm;
  return "hex";
}

/** 循环切换颜色格式：hex -> rgb -> hsl -> hex。 */
export function nextColorFormat(format: ColorFormat): ColorFormat {
  const idx = FORMAT_ORDER.indexOf(format);
  return FORMAT_ORDER[(idx + 1) % FORMAT_ORDER.length] ?? "hex";
}

/** 返回颜色格式的大写徽标文案。 */
export function colorFormatLabel(format: ColorFormat): string {
  switch (format) {
    case "rgb":
      return "RGB";
    case "hsl":
      return "HSL";
    case "hex":
      return "HEX";
  }
}

/** 将 RGB 转换为大写 #RRGGBB。 */
export function rgbToHex(c: RgbColor): string {
  const hex = (n: number): string => clampByte(n).toString(16).padStart(2, "0").toUpperCase();
  return `#${hex(c.r)}${hex(c.g)}${hex(c.b)}`;
}

/** 将 RGB 转换为整数 HSL（h: 0..359, s/l: 0..100）。 */
export function rgbToHsl(c: RgbColor): HslColor {
  const r = clampByte(c.r) / 255;
  const g = clampByte(c.g) / 255;
  const b = clampByte(c.b) / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const d = max - min;
  const l = (max + min) / 2;

  if (d === 0) {
    return { h: 0, s: 0, l: Math.round(l * 100) };
  }

  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  switch (max) {
    case r:
      h = (g - b) / d + (g < b ? 6 : 0);
      break;
    case g:
      h = (b - r) / d + 2;
      break;
    default:
      h = (r - g) / d + 4;
      break;
  }
  return {
    h: Math.round(h * 60) % 360,
    s: Math.round(s * 100),
    l: Math.round(l * 100),
  };
}

/** 按指定格式输出最终复制/展示字符串。 */
export function formatColor(c: RgbColor, format: ColorFormat): string {
  const r = clampByte(c.r);
  const g = clampByte(c.g);
  const b = clampByte(c.b);
  switch (format) {
    case "rgb":
      return `rgb(${r}, ${g}, ${b})`;
    case "hsl": {
      const hsl = rgbToHsl({ r, g, b });
      return `hsl(${hsl.h}, ${hsl.s}%, ${hsl.l}%)`;
    }
    case "hex":
      return rgbToHex({ r, g, b });
  }
}

/** 从原始 RGBA 字节缓冲按整像素采样；越界或缓冲长度不足时返回 null。 */
export function sampleRgbaPixel(
  pixels: Uint8ClampedArray,
  width: number,
  height: number,
  x: number,
  y: number,
): RgbColor | null {
  if (width <= 0 || height <= 0) return null;
  const px = Math.floor(x);
  const py = Math.floor(y);
  if (px < 0 || py < 0 || px >= width || py >= height) return null;
  const idx = (py * width + px) * 4;
  if (idx + 2 >= pixels.length) return null;
  return {
    r: pixels[idx] ?? 0,
    g: pixels[idx + 1] ?? 0,
    b: pixels[idx + 2] ?? 0,
  };
}

/**
 * 将拾色放大镜放在光标附近：优先右下方，空间不足时自动翻转至左/上方，并钳位到安全边距内。
 */
export function placeLoupeNearCursor(
  cursorX: number,
  cursorY: number,
  loupeW: number,
  loupeH: number,
  viewW: number,
  viewH: number,
  offset = 18,
  margin = 10,
): { left: number; top: number } {
  const maxLeft = Math.max(margin, viewW - loupeW - margin);
  const maxTop = Math.max(margin, viewH - loupeH - margin);

  const preferRight = cursorX + offset + loupeW <= viewW - margin;
  const rawLeft = preferRight ? cursorX + offset : cursorX - offset - loupeW;

  const preferBottom = cursorY + offset + loupeH <= viewH - margin;
  const rawTop = preferBottom ? cursorY + offset : cursorY - offset - loupeH;

  return {
    left: Math.round(Math.max(margin, Math.min(maxLeft, rawLeft))),
    top: Math.round(Math.max(margin, Math.min(maxTop, rawTop))),
  };
}
