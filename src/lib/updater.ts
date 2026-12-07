export type CheckTrigger = "scheduled" | "settings_open" | "manual";

export type UpdateStatus =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "upToDate" }
  | { kind: "available"; version: string; notes: string | null; pubDate: string | null }
  | { kind: "downloading"; version: string; downloaded: number; total: number | null }
  | { kind: "installing"; version: string }
  | { kind: "error"; message: string };

export interface UpdateSnapshot {
  currentVersion: string;
  autoCheck: boolean;
  lastCheckedAt: number | null;
  status: UpdateStatus;
}

export function formatVersion(version: string): string {
  const trimmed = version.trim();
  if (!trimmed) return "";
  return trimmed.startsWith("v") || trimmed.startsWith("V") ? `v${trimmed.slice(1)}` : `v${trimmed}`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const digits = idx === 0 ? 0 : value >= 100 ? 0 : 1;
  return `${value.toFixed(digits)} ${units[idx]}`;
}

export function calcDownloadPercent(downloaded: number, total: number | null): number | null {
  if (total === null || !Number.isFinite(total) || total <= 0) return null;
  if (!Number.isFinite(downloaded) || downloaded <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((downloaded / total) * 100)));
}

export function formatLastChecked(epochSecs: number | null, nowMs = Date.now()): string {
  if (epochSecs === null || !Number.isFinite(epochSecs) || epochSecs <= 0) {
    return "尚未检查";
  }
  const diffSecs = Math.floor(nowMs / 1000) - Math.floor(epochSecs);
  if (diffSecs >= 0 && diffSecs < 60) {
    return "刚刚";
  }
  if (diffSecs >= 60 && diffSecs < 3600) {
    return `${Math.floor(diffSecs / 60)} 分钟前`;
  }
  if (diffSecs >= 3600 && diffSecs < 86400) {
    return `${Math.floor(diffSecs / 3600)} 小时前`;
  }
  const date = new Date(epochSecs * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}
