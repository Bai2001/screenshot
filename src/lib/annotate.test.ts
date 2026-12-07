import { describe, expect, it } from "vitest";

import {
  WIDTH_PRESETS,
  arrowPolygon,
  createStroke,
  mosaicBlockSize,
  strokeBounds,
  textFontSize,
} from "./annotate";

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

describe("arrowPolygon", () => {
  it("零长度起点与终点重合时返回 null", () => {
    expect(arrowPolygon({ x: 100, y: 100 }, { x: 100, y: 100 }, 4)).toBeNull();
  });

  it("正常水平与斜向箭头返回 7 个顶点且箭杆不穿出三角形", () => {
    const cases = [
      { from: { x: 0, y: 0 }, to: { x: 120, y: 0 } },
      { from: { x: 20, y: 30 }, to: { x: 140, y: 120 } },
    ];

    for (const { from, to } of cases) {
      const dx = to.x - from.x;
      const dy = to.y - from.y;
      const length = Math.hypot(dx, dy);
      const ux = dx / length;
      const uy = dy / length;
      const px = -uy;
      const py = ux;

      for (const width of WIDTH_PRESETS) {
        const poly = arrowPolygon(from, to, width);
        expect(poly).not.toBeNull();
        expect(poly).toHaveLength(7);
        const [tip, leftWing, leftNeck, leftTail, rightTail, rightNeck, rightWing] = poly!;

        expect(tip).toEqual(to);

        const axial = (p: { x: number; y: number }) => (p.x - from.x) * ux + (p.y - from.y) * uy;
        const lateral = (p: { x: number; y: number }) => (p.x - from.x) * px + (p.y - from.y) * py;

        const baseAxial = axial(leftWing!);
        expect(baseAxial).toBeLessThan(length);
        expect(baseAxial).toBeGreaterThan(0);

        expect(axial(rightWing!)).toBeCloseTo(baseAxial, 6);
        expect(axial(leftNeck!)).toBeCloseTo(baseAxial, 6);
        expect(axial(rightNeck!)).toBeCloseTo(baseAxial, 6);
        expect(axial(leftTail!)).toBeCloseTo(0, 6);
        expect(axial(rightTail!)).toBeCloseTo(0, 6);

        const wingHalfW = Math.abs(lateral(leftWing!));
        const neckHalfW = Math.abs(lateral(leftNeck!));
        expect(neckHalfW).toBeCloseTo(width / 2, 6);
        expect(neckHalfW).toBeLessThan(wingHalfW);
        expect(lateral(rightWing!)).toBeCloseTo(-wingHalfW, 6);
        expect(lateral(leftTail!)).toBeCloseTo(neckHalfW, 6);
        expect(lateral(rightTail!)).toBeCloseTo(-neckHalfW, 6);
      }
    }
  });

  it("极短箭头退化为 3 顶点三角形，底边位于起点且不向后穿出", () => {
    const from = { x: 10, y: 20 };
    const to = { x: 18, y: 20 };
    const poly = arrowPolygon(from, to, 4);
    expect(poly).not.toBeNull();
    expect(poly).toHaveLength(3);
    const [tip, leftWing, rightWing] = poly!;
    expect(tip).toEqual(to);
    expect(leftWing!.x).toBeCloseTo(from.x, 6);
    expect(rightWing!.x).toBeCloseTo(from.x, 6);
    expect(leftWing!.y).toBeGreaterThan(from.y);
    expect(rightWing!.y).toBeLessThan(from.y);
  });
});
