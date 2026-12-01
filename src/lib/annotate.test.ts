import { describe, expect, it } from "vitest";

import { createStroke, mosaicBlockSize, strokeBounds, textFontSize } from "./annotate";

describe("textFontSize", () => {
  it("在不同 DPI 下保持可读下限并随线宽放大", () => {
    expect(textFontSize(2, 1)).toBe(12);
    expect(textFontSize(4, 1)).toBe(24);
    expect(textFontSize(2, 1.5)).toBe(18);
    expect(textFontSize(2, 2)).toBe(24);
    expect(textFontSize(6, 1.5)).toBe(36);
  });

  it("dpr 小于等于 0 时按 1 处理", () => {
    expect(textFontSize(2, 0)).toBe(12);
    expect(textFontSize(2, -1)).toBe(12);
  });
});

describe("mosaicBlockSize", () => {
  it("按线宽档位 2/4/6 生成对应颗粒大小", () => {
    expect(mosaicBlockSize(2)).toBe(8);
    expect(mosaicBlockSize(4)).toBe(16);
    expect(mosaicBlockSize(6)).toBe(24);
  });
});

describe("createStroke / strokeBounds", () => {
  it("初始化起点与终点并正确计算归一化包围盒", () => {
    const stroke = createStroke("rect", "#FF3B30", 4, { x: 120, y: 80 });
    stroke.points[1] = { x: 40, y: 20 };
    expect(strokeBounds(stroke)).toEqual({ x: 40, y: 20, w: 80, h: 60 });
  });
});
