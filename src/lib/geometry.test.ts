import { describe, expect, it } from "vitest";

import {
  clampRect,
  clampRectBounds,
  clampZoom,
  cssToPhysical,
  findWindowAtPoint,
  intersectRect,
  normalizeRect,
  physicalToCss,
  placePanelNearAnchor,
  placeToolbarNearSelection,
  pointInRect,
} from "./geometry";

describe("normalizeRect", () => {
  it("从右下往左上拖也得到正矩形", () => {
    expect(normalizeRect(300, 200, 100, 50)).toEqual({ x: 100, y: 50, w: 200, h: 150 });
  });

  it("同一端点得到零尺寸", () => {
    expect(normalizeRect(10, 10, 10, 10)).toEqual({ x: 10, y: 10, w: 0, h: 0 });
  });
});

describe("clampRect", () => {
  it("把超出显示器边界的矩形裁剪回边界内", () => {
    expect(clampRect({ x: -20, y: -20, w: 2000, h: 2000 }, 1920, 1080)).toEqual({
      x: 0,
      y: 0,
      w: 1920,
      h: 1080,
    });
  });

  it("负起点裁剪时会同步扣除被裁掉的宽高", () => {
    expect(clampRect({ x: -20, y: 10, w: 100, h: 50 }, 1920, 1080)).toEqual({
      x: 0,
      y: 10,
      w: 80,
      h: 50,
    });
  });

  it("起点已在边界外时宽度归零", () => {
    expect(clampRect({ x: 2000, y: 0, w: 100, h: 100 }, 1920, 1080)).toEqual({
      x: 1920,
      y: 0,
      w: 0,
      h: 100,
    });
  });
});

describe("clampRectBounds", () => {
  it("支持含负坐标的多屏虚拟桌面边界裁剪", () => {
    const desktop = { x: -1920, y: 0, w: 4480, h: 1440 };
    expect(clampRectBounds({ x: -2100, y: -50, w: 1000, h: 600 }, desktop)).toEqual({
      x: -1920,
      y: 0,
      w: 820,
      h: 550,
    });
  });
});

describe("intersectRect", () => {
  it("计算跨屏选区在单个显示器上的局部交集", () => {
    const sel = { x: 1800, y: 100, w: 400, h: 300 };
    const mon0 = { x: 0, y: 0, w: 1920, h: 1080 };
    const mon1 = { x: 1920, y: 0, w: 2560, h: 1440 };
    expect(intersectRect(sel, mon0)).toEqual({ x: 1800, y: 100, w: 120, h: 300 });
    expect(intersectRect(sel, mon1)).toEqual({ x: 1920, y: 100, w: 280, h: 300 });
  });

  it("不相交时返回 null", () => {
    expect(
      intersectRect({ x: 0, y: 0, w: 100, h: 100 }, { x: 200, y: 0, w: 100, h: 100 }),
    ).toBeNull();
  });
});

describe("placePanelNearAnchor", () => {
  it("右侧空间充足时优先放到选区右侧对齐", () => {
    expect(
      placePanelNearAnchor({
        anchor: { x: 100, y: 120, w: 400, h: 300 },
        panelW: 420,
        panelH: 240,
        viewW: 1920,
        viewH: 1080,
        toolbarBelow: true,
      }),
    ).toEqual({ x: 512, y: 120 });
  });

  it("右侧不足时自动放到选区左侧", () => {
    expect(
      placePanelNearAnchor({
        anchor: { x: 1300, y: 120, w: 500, h: 300 },
        panelW: 420,
        panelH: 240,
        viewW: 1920,
        viewH: 1080,
        toolbarBelow: true,
      }),
    ).toEqual({ x: 868, y: 120 });
  });

  it("左右均不足时放到选区下方并避开下方工具条", () => {
    expect(
      placePanelNearAnchor({
        anchor: { x: 260, y: 100, w: 1400, h: 300 },
        panelW: 420,
        panelH: 240,
        viewW: 1920,
        viewH: 1080,
        toolbarBelow: true,
      }),
    ).toEqual({ x: 260, y: 516 });
  });

  it("下放也超出底边时放到上方并避开上方工具条", () => {
    expect(
      placePanelNearAnchor({
        anchor: { x: 260, y: 650, w: 1400, h: 350 },
        panelW: 420,
        panelH: 240,
        viewW: 1920,
        viewH: 1080,
        toolbarBelow: false,
      }),
    ).toEqual({ x: 260, y: 294 });
  });

  it("全屏超大选区回退停靠在右上内侧安全区", () => {
    expect(
      placePanelNearAnchor({
        anchor: { x: 0, y: 0, w: 1920, h: 1080 },
        panelW: 420,
        panelH: 240,
        viewW: 1920,
        viewH: 1080,
        toolbarBelow: false,
      }),
    ).toEqual({ x: 1488, y: 12 });
  });
});

describe("findWindowAtPoint", () => {
  const monitors = [
    { x: 0, y: 0, w: 1920, h: 1080 },
    { x: 1920, y: 0, w: 2560, h: 1440 },
  ];
  const topWin = { x: 200, y: 150, w: 500, h: 400 };
  const backWin = { x: 100, y: 100, w: 800, h: 600 };

  it("重叠窗口按 Z 序优先命中顶层窗口", () => {
    expect(findWindowAtPoint([topWin, backWin], monitors, 300, 300)).toEqual(topWin);
    expect(findWindowAtPoint([topWin, backWin], monitors, 750, 300)).toEqual(backWin);
  });

  it("空白桌面回退命中光标所在显示器", () => {
    expect(findWindowAtPoint([topWin, backWin], monitors, 2200, 500)).toEqual(monitors[1]);
  });

  it("超出所有显示器范围返回 null", () => {
    expect(findWindowAtPoint([topWin, backWin], monitors, -100, 500)).toBeNull();
  });

  it("两屏接缝上的像素只命中右屏", () => {
    const longWin = { x: 100, y: 0, w: 3800, h: 400 };
    // 1920 是左屏的右边界（半开区间之外）、右屏的起点。
    expect(findWindowAtPoint([longWin], monitors, 1919, 200)).toEqual(longWin);
    expect(findWindowAtPoint([], monitors, 1920, 200)).toEqual(monitors[1]);
    expect(findWindowAtPoint([], monitors, 1919, 200)).toEqual(monitors[0]);
  });
});

describe("placeToolbarNearSelection", () => {
  it("常规选区优先放在下方", () => {
    expect(
      placeToolbarNearSelection({
        local: { x: 100, y: 120, w: 400, h: 300 },
        selectionStartsLeftOfView: false,
        viewW: 1920,
        viewH: 1080,
      }),
    ).toEqual({ left: 100, top: 430, anchorBottom: false, placement: "below" });
  });

  it("贴近底边时自动翻转到上方", () => {
    expect(
      placeToolbarNearSelection({
        local: { x: 100, y: 650, w: 500, h: 410 },
        selectionStartsLeftOfView: false,
        viewW: 1920,
        viewH: 1080,
      }),
    ).toEqual({ left: 100, top: 640, anchorBottom: true, placement: "above" });
  });

  it("全屏或最大化窗口时停靠在底部内侧，不飞出屏幕顶部", () => {
    expect(
      placeToolbarNearSelection({
        local: { x: 0, y: 0, w: 1920, h: 1080 },
        selectionStartsLeftOfView: false,
        viewW: 1920,
        viewH: 1080,
      }),
    ).toEqual({ left: 8, top: 1070, anchorBottom: true, placement: "inside-bottom" });
  });
});

describe("clampZoom", () => {
  it("限制在 0.1 到 5 之间", () => {
    expect(clampZoom(0.01)).toBe(0.1);
    expect(clampZoom(9)).toBe(5);
    expect(clampZoom(1.5)).toBe(1.5);
  });

  it("非法输入回退到 1", () => {
    expect(clampZoom(Number.NaN)).toBe(1);
  });
});

describe("像素换算", () => {
  it("200% 缩放下 100 CSS 像素等于 200 物理像素", () => {
    expect(cssToPhysical(100, 2)).toBe(200);
    expect(physicalToCss(200, 2)).toBe(100);
  });

  it("dpr 为 0 时按 1 处理", () => {
    expect(cssToPhysical(7, 0)).toBe(7);
    expect(physicalToCss(7, 0)).toBe(7);
  });
});

describe("pointInRect", () => {
  const rect = { x: 10, y: 10, w: 100, h: 50 };

  it("内部与边界都算命中", () => {
    expect(pointInRect(rect, 10, 10)).toBe(true);
    expect(pointInRect(rect, 110, 60)).toBe(true);
  });

  it("外部不算命中", () => {
    expect(pointInRect(rect, 5, 30)).toBe(false);
    expect(pointInRect(rect, 60, 61)).toBe(false);
  });
});
