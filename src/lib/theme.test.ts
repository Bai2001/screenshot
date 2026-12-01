import { afterEach, describe, expect, it, vi } from "vitest";

import { applyTheme, normalizeTheme, resolveEffectiveTheme } from "./theme";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("normalizeTheme", () => {
  it("规整浅色、深色与未知输入", () => {
    expect(normalizeTheme("light")).toBe("light");
    expect(normalizeTheme(" DARK ")).toBe("dark");
    expect(normalizeTheme("system")).toBe("system");
    expect(normalizeTheme(undefined)).toBe("system");
    expect(normalizeTheme("sepia")).toBe("system");
  });
});

describe("resolveEffectiveTheme", () => {
  it("跟随系统模式下按系统偏好解析，否则使用固定主题", () => {
    expect(resolveEffectiveTheme("system", false)).toBe("light");
    expect(resolveEffectiveTheme("system", true)).toBe("dark");
    expect(resolveEffectiveTheme("light", true)).toBe("light");
    expect(resolveEffectiveTheme("dark", false)).toBe("dark");
  });
});

describe("applyTheme", () => {
  it("同步更新 meta color-scheme、root data-theme 与 localStorage", () => {
    const meta = { content: "light dark" };
    const dataset: Record<string, string> = {};
    const storage = new Map<string, string>();
    vi.stubGlobal("document", {
      querySelector: (selector: string) => (selector === 'meta[name="color-scheme"]' ? meta : null),
      documentElement: { dataset },
    });
    vi.stubGlobal("localStorage", {
      setItem: (k: string, v: string) => storage.set(k, v),
      removeItem: (k: string) => storage.delete(k),
    });

    applyTheme("light");
    expect(meta.content).toBe("light");
    expect(dataset.theme).toBe("light");
    expect(storage.get("color-scheme")).toBe("light");

    applyTheme("dark");
    expect(meta.content).toBe("dark");
    expect(dataset.theme).toBe("dark");
    expect(storage.get("color-scheme")).toBe("dark");

    applyTheme("system");
    expect(meta.content).toBe("light dark");
    expect(dataset.theme).toBe("system");
    expect(storage.has("color-scheme")).toBe(false);
  });
});
