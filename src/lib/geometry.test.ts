import { describe, expect, it } from "vitest";

import {
  clampRect,
  clampRectBounds,
  clampZoom,
  cssToPhysical,
  cursorForSelectionHit,
  findWindowAtPoint,
  hitTestSelection,
  intersectRect,
  moveRect,
  normalizeRect,
  physicalToCss,
  placePanelNearAnchor,
  placeToolbarNearSelection,
  pointInRect,
  resizeRect,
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

describe("hitTestSelection", () => {
  const rect = { x: 100, y: 100, w: 200, h: 120 };

  it("命中四角手柄与四条边", () => {
    expect(hitTestSelection(rect, 100, 100)).toBe("nw");
    expect(hitTestSelection(rect, 300, 100)).toBe("ne");
    expect(hitTestSelection(rect, 300, 220)).toBe("se");
    expect(hitTestSelection(rect, 100, 220)).toBe("sw");

    expect(hitTestSelection(rect, 200, 100)).toBe("n");
    expect(hitTestSelection(rect, 200, 220)).toBe("s");
    expect(hitTestSelection(rect, 100, 160)).toBe("w");
    expect(hitTestSelection(rect, 300, 160)).toBe("e");
  });

  it("角落附近优先于边命中", () => {
    expect(hitTestSelection(rect, 106, 102)).toBe("nw");
    expect(hitTestSelection(rect, 296, 217)).toBe("se");
  });

  it("小矩形上按最近角命中，不被 nw 抢走", () => {
    const tiny = { x: 50, y: 50, w: 10, h: 10 };
    expect(hitTestSelection(tiny, 59, 59)).toBe("se");
    expect(hitTestSelection(tiny, 59, 51)).toBe("ne");
    expect(hitTestSelection(tiny, 51, 59)).toBe("sw");
    expect(hitTestSelection(tiny, 51, 51)).toBe("nw");
  });

  it("allowMove 控制内部是否命中 move，但不影响手柄和边", () => {
    expect(hitTestSelection(rect, 200, 160, { allowMove: true })).toBe("move");
    expect(hitTestSelection(rect, 200, 160, { allowMove: false })).toBeNull();
    expect(hitTestSelection(rect, 100, 100, { allowMove: false })).toBe("nw");
    expect(hitTestSelection(rect, 200, 100, { allowMove: false })).toBe("n");
  });

  it("选区外部或退化空矩形返回 null", () => {
    expect(hitTestSelection(rect, 50, 50)).toBeNull();
    expect(hitTestSelection({ x: 10, y: 10, w: 0, h: 50 }, 10, 20)).toBeNull();
    expect(hitTestSelection({ x: 10, y: 10, w: 50, h: 0 }, 20, 10)).toBeNull();
  });
});

describe("resizeRect", () => {
  const start = { x: 100, y: 100, w: 200, h: 150 };
  const bounds = { x: 0, y: 0, w: 1920, h: 1080 };

  it("拖动各个手柄仅调整对应边", () => {
    expect(resizeRect(start, "nw", -20, -10, bounds)).toEqual({
      x: 80,
      y: 90,
      w: 220,
      h: 160,
    });
    expect(resizeRect(start, "n", 30, -15, bounds)).toEqual({
      x: 100,
      y: 85,
      w: 200,
      h: 165,
    });
    expect(resizeRect(start, "ne", 25, -10, bounds)).toEqual({
      x: 100,
      y: 90,
      w: 225,
      h: 160,
    });
    expect(resizeRect(start, "e", 40, 25, bounds)).toEqual({
      x: 100,
      y: 100,
      w: 240,
      h: 150,
    });
    expect(resizeRect(start, "se", 30, 20, bounds)).toEqual({
      x: 100,
      y: 100,
      w: 230,
      h: 170,
    });
    expect(resizeRect(start, "s", 15, 35, bounds)).toEqual({
      x: 100,
      y: 100,
      w: 200,
      h: 185,
    });
    expect(resizeRect(start, "sw", -10, 20, bounds)).toEqual({
      x: 90,
      y: 100,
      w: 210,
      h: 170,
    });
    expect(resizeRect(start, "w", -30, 50, bounds)).toEqual({
      x: 70,
      y: 100,
      w: 230,
      h: 150,
    });
  });

  it("支持负坐标多屏边界裁剪且不移动静止对边", () => {
    const multiBounds = { x: -1920, y: 0, w: 3840, h: 1080 };
    const multiStart = { x: -1800, y: 50, w: 300, h: 200 };
    expect(resizeRect(multiStart, "nw", -500, -100, multiBounds)).toEqual({
      x: -1920,
      y: 0,
      w: 420,
      h: 250,
    });
    expect(resizeRect({ x: 1700, y: 900, w: 150, h: 100 }, "se", 300, 300, multiBounds)).toEqual({
      x: 1700,
      y: 900,
      w: 220,
      h: 180,
    });
  });

  it("拖过对边时自然翻转并保持正宽高", () => {
    // 右边向左拖过左边 (x=100)
    expect(resizeRect(start, "e", -260, 0, bounds)).toEqual({
      x: 40,
      y: 100,
      w: 60,
      h: 150,
    });
    // 左上角向右下拖过右下角 (300, 250)
    expect(resizeRect(start, "nw", 250, 200, bounds)).toEqual({
      x: 300,
      y: 250,
      w: 50,
      h: 50,
    });
  });

  it("恰好拖到对边或贴紧屏幕边缘时仍保持最小尺寸", () => {
    const atZero = resizeRect(start, "e", -200, 0, bounds, 3);
    expect(atZero.w).toBeGreaterThanOrEqual(3);
    expect(atZero.x).toBe(100);

    const edge = { x: 0, y: 0, w: 20, h: 20 };
    const clampedMin = resizeRect(edge, "w", 20, 0, bounds, 3);
    expect(clampedMin).toEqual({ x: 17, y: 0, w: 3, h: 20 });
  });
});

describe("moveRect", () => {
  const start = { x: 100, y: 80, w: 200, h: 120 };
  const bounds = { x: -1920, y: 0, w: 3840, h: 1080 };

  it("正常平移保持宽高不变", () => {
    expect(moveRect(start, 45, -30, bounds)).toEqual({ x: 145, y: 50, w: 200, h: 120 });
  });

  it("撞到边界时停在边缘而不压缩宽高", () => {
    expect(moveRect(start, -5000, -500, bounds)).toEqual({ x: -1920, y: 0, w: 200, h: 120 });
    expect(moveRect(start, 5000, 5000, bounds)).toEqual({ x: 1720, y: 960, w: 200, h: 120 });
  });
});

describe("cursorForSelectionHit", () => {
  it("把命中部位映射到对应 CSS 光标", () => {
    expect(cursorForSelectionHit("nw")).toBe("nwse-resize");
    expect(cursorForSelectionHit("se")).toBe("nwse-resize");
    expect(cursorForSelectionHit("ne")).toBe("nesw-resize");
    expect(cursorForSelectionHit("sw")).toBe("nesw-resize");
    expect(cursorForSelectionHit("n")).toBe("ns-resize");
    expect(cursorForSelectionHit("s")).toBe("ns-resize");
    expect(cursorForSelectionHit("e")).toBe("ew-resize");
    expect(cursorForSelectionHit("w")).toBe("ew-resize");
    expect(cursorForSelectionHit("move")).toBe("move");
    expect(cursorForSelectionHit(null)).toBe("crosshair");
  });
});
