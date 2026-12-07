import { describe, expect, it } from "vitest";

import { calcDownloadPercent, formatBytes, formatLastChecked, formatVersion } from "./updater";

describe("formatVersion", () => {
  it("normalizes leading v prefix", () => {
    expect(formatVersion("0.1.0")).toBe("v0.1.0");
    expect(formatVersion("v0.2.0")).toBe("v0.2.0");
    expect(formatVersion(" V1.0.0 ")).toBe("v1.0.0");
    expect(formatVersion("")).toBe("");
  });
});

describe("formatBytes", () => {
  it("formats byte sizes cleanly", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(10 * 1024 * 1024)).toBe("10.0 MB");
  });
});

describe("calcDownloadPercent", () => {
  it("handles known, unknown, and boundary totals", () => {
    expect(calcDownloadPercent(50, null)).toBeNull();
    expect(calcDownloadPercent(50, 0)).toBeNull();
    expect(calcDownloadPercent(0, 100)).toBe(0);
    expect(calcDownloadPercent(45, 100)).toBe(45);
    expect(calcDownloadPercent(150, 100)).toBe(100);
  });
});

describe("formatLastChecked", () => {
  it("formats relative and absolute timestamps", () => {
    const now = 1_700_000_000_000;
    const nowSecs = now / 1000;
    expect(formatLastChecked(null, now)).toBe("尚未检查");
    expect(formatLastChecked(nowSecs - 20, now)).toBe("刚刚");
    expect(formatLastChecked(nowSecs - 5 * 60, now)).toBe("5 分钟前");
    expect(formatLastChecked(nowSecs - 3 * 3600, now)).toBe("3 小时前");

    const oldSecs = nowSecs - 2 * 86400;
    const expectedDate = new Date(oldSecs * 1000);
    const pad = (n: number) => String(n).padStart(2, "0");
    const expected = `${expectedDate.getFullYear()}-${pad(expectedDate.getMonth() + 1)}-${pad(expectedDate.getDate())} ${pad(expectedDate.getHours())}:${pad(expectedDate.getMinutes())}`;
    expect(formatLastChecked(oldSecs, now)).toBe(expected);
  });
});
