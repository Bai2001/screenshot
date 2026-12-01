import { describe, expect, it } from "vitest";

import {
  colorFormatLabel,
  formatColor,
  nextColorFormat,
  normalizeColorFormat,
  placeLoupeNearCursor,
  rgbToHex,
  rgbToHsl,
  sampleRgbaPixel,
} from "./color";

describe("color format helpers", () => {
  it("规整颜色格式并在无效输入时回退 hex", () => {
    expect(normalizeColorFormat("hex")).toBe("hex");
    expect(normalizeColorFormat(" RGB ")).toBe("rgb");
    expect(normalizeColorFormat("hsl")).toBe("hsl");
    expect(normalizeColorFormat(null)).toBe("hex");
    expect(normalizeColorFormat("cmyk")).toBe("hex");
  });

  it("按 HEX -> RGB -> HSL -> HEX 循环切换", () => {
    expect(nextColorFormat("hex")).toBe("rgb");
    expect(nextColorFormat("rgb")).toBe("hsl");
    expect(nextColorFormat("hsl")).toBe("hex");
    expect(colorFormatLabel("hex")).toBe("HEX");
    expect(colorFormatLabel("rgb")).toBe("RGB");
    expect(colorFormatLabel("hsl")).toBe("HSL");
  });
});

describe("rgb conversion and formatting", () => {
  it("将 RGB 转为大写 HEX 并钳位越界分量", () => {
    expect(rgbToHex({ r: 0, g: 0, b: 0 })).toBe("#000000");
    expect(rgbToHex({ r: 255, g: 255, b: 255 })).toBe("#FFFFFF");
    expect(rgbToHex({ r: 47, g: 128, b: 237 })).toBe("#2F80ED");
    expect(rgbToHex({ r: -10, g: 300, b: 15.6 })).toBe("#00FF10");
  });

  it("正确计算常见色彩的整数 HSL", () => {
    expect(rgbToHsl({ r: 0, g: 0, b: 0 })).toEqual({ h: 0, s: 0, l: 0 });
    expect(rgbToHsl({ r: 255, g: 255, b: 255 })).toEqual({ h: 0, s: 0, l: 100 });
    expect(rgbToHsl({ r: 255, g: 0, b: 0 })).toEqual({ h: 0, s: 100, l: 50 });
    expect(rgbToHsl({ r: 0, g: 255, b: 0 })).toEqual({ h: 120, s: 100, l: 50 });
    expect(rgbToHsl({ r: 0, g: 0, b: 255 })).toEqual({ h: 240, s: 100, l: 50 });
    expect(rgbToHsl({ r: 47, g: 128, b: 237 })).toEqual({ h: 214, s: 84, l: 56 });
  });

  it("按目标格式输出字符串", () => {
    const accent = { r: 47, g: 128, b: 237 };
    expect(formatColor(accent, "hex")).toBe("#2F80ED");
    expect(formatColor(accent, "rgb")).toBe("rgb(47, 128, 237)");
    expect(formatColor(accent, "hsl")).toBe("hsl(214, 84%, 56%)");
  });
});

describe("sampleRgbaPixel", () => {
  it("读取正常与边界像素，越界或缓冲不足返回 null", () => {
    const pixels = new Uint8ClampedArray([
      10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
    ]);
    expect(sampleRgbaPixel(pixels, 2, 2, 0, 0)).toEqual({ r: 10, g: 20, b: 30 });
    expect(sampleRgbaPixel(pixels, 2, 2, 1.9, 1.8)).toEqual({ r: 100, g: 110, b: 120 });
    expect(sampleRgbaPixel(pixels, 2, 2, -1, 0)).toBeNull();
    expect(sampleRgbaPixel(pixels, 2, 2, 2, 0)).toBeNull();
    expect(sampleRgbaPixel(pixels, 2, 2, 0, 2)).toBeNull();
    expect(sampleRgbaPixel(pixels.subarray(0, 6), 2, 2, 1, 0)).toBeNull();
  });
});

describe("placeLoupeNearCursor", () => {
  const viewW = 1920;
  const viewH = 1080;
  const w = 204;
  const h = 188;

  it("常规位置优先放在光标右下方", () => {
    expect(placeLoupeNearCursor(400, 300, w, h, viewW, viewH)).toEqual({
      left: 418,
      top: 318,
    });
  });

  it("靠近右边缘时向左侧翻转", () => {
    expect(placeLoupeNearCursor(1880, 300, w, h, viewW, viewH)).toEqual({
      left: 1658,
      top: 318,
    });
  });

  it("靠近底边缘时向上方翻转", () => {
    expect(placeLoupeNearCursor(400, 1020, w, h, viewW, viewH)).toEqual({
      left: 418,
      top: 814,
    });
  });

  it("靠近右下角时同时向左上翻转", () => {
    expect(placeLoupeNearCursor(1890, 1050, w, h, viewW, viewH)).toEqual({
      left: 1668,
      top: 844,
    });
  });
});
