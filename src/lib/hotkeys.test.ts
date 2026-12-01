import { describe, expect, it } from "vitest";

import {
  DEFAULT_HOTKEYS,
  eventToShortcut,
  isCtrlCShortcut,
  matchesShortcut,
  mergeHotkeys,
  normalizeShortcut,
  parseShortcut,
  validateHotkeys,
} from "./hotkeys";

function makeKeyEvent(init: {
  key: string;
  code?: string;
  ctrlKey?: boolean;
  metaKey?: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
}): KeyboardEvent {
  return {
    key: init.key,
    code: init.code ?? "",
    ctrlKey: Boolean(init.ctrlKey),
    metaKey: Boolean(init.metaKey),
    shiftKey: Boolean(init.shiftKey),
    altKey: Boolean(init.altKey),
  } as KeyboardEvent;
}

describe("parseShortcut & normalizeShortcut", () => {
  it("规整常见键名与修饰键顺序", () => {
    expect(normalizeShortcut("escape")).toBe("Esc");
    expect(normalizeShortcut("ctrl + s")).toBe("Ctrl+S");
    expect(normalizeShortcut("alt+shift+ctrl+a")).toBe("Ctrl+Shift+Alt+A");
    expect(normalizeShortcut("f1")).toBe("F1");
    expect(normalizeShortcut("prtsc")).toBe("PrintScreen");
    expect(parseShortcut("")).toBeNull();
    expect(parseShortcut("Ctrl+Shift")).toBeNull();
    expect(parseShortcut("A+B")).toBeNull();
  });
});

describe("matchesShortcut & eventToShortcut", () => {
  it("严格匹配 Ctrl/Shift/Alt 组合并忽略单独修饰键", () => {
    expect(eventToShortcut(makeKeyEvent({ key: "Control", ctrlKey: true }))).toBeNull();
    expect(eventToShortcut(makeKeyEvent({ key: "s", code: "KeyS", ctrlKey: true }))).toBe("Ctrl+S");
    expect(eventToShortcut(makeKeyEvent({ key: "!", code: "Digit1", shiftKey: true }))).toBe(
      "Shift+1",
    );

    const shiftC = makeKeyEvent({ key: "C", code: "KeyC", shiftKey: true });
    expect(matchesShortcut(shiftC, "Shift+C")).toBe(true);
    expect(matchesShortcut(shiftC, "Ctrl+C")).toBe(false);

    const cmdS = makeKeyEvent({ key: "s", code: "KeyS", metaKey: true });
    expect(matchesShortcut(cmdS, "Ctrl+S")).toBe(true);

    const esc = makeKeyEvent({ key: "Escape", code: "Escape" });
    expect(matchesShortcut(esc, "Esc")).toBe(true);
  });

  it("正确识别纯 Ctrl+C 配置", () => {
    expect(isCtrlCShortcut("Ctrl+C")).toBe(true);
    expect(isCtrlCShortcut("cmd+c")).toBe(true);
    expect(isCtrlCShortcut("Shift+C")).toBe(false);
    expect(isCtrlCShortcut("Enter")).toBe(false);
  });
});

describe("mergeHotkeys & validateHotkeys", () => {
  it("兼容旧版仅含 capture 的配置", () => {
    expect(mergeHotkeys({ capture: "alt+f2" })).toEqual({
      ...DEFAULT_HOTKEYS,
      capture: "Alt+F2",
    });
  });

  it("检测应用内快捷键冲突和非法格式", () => {
    expect(validateHotkeys({ ...DEFAULT_HOTKEYS })).toBeNull();
    expect(validateHotkeys({ ...DEFAULT_HOTKEYS, copy: "Ctrl+S" })).toContain("冲突");
    expect(validateHotkeys({ ...DEFAULT_HOTKEYS, pin: "Ctrl+" })).toContain("格式无效");
  });
});
