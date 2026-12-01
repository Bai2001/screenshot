import { load } from "@tauri-apps/plugin-store";

export interface HotkeySettings {
  capture: string;
  copy: string;
  save: string;
  pin: string;
  ocrCopy: string;
  undo: string;
  redo: string;
  cancel: string;
}

export type HotkeyField = keyof HotkeySettings;

export interface ParsedShortcut {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  key: string;
}

export interface HotkeyItemMeta {
  key: HotkeyField;
  label: string;
  scope: "全局" | "截图 / 贴图" | "截图";
  placeholder: string;
}

export const DEFAULT_HOTKEYS: Readonly<HotkeySettings> = {
  capture: "F1",
  copy: "Ctrl+C",
  save: "Ctrl+S",
  pin: "Ctrl+T",
  ocrCopy: "Shift+C",
  undo: "Ctrl+Z",
  redo: "Ctrl+Y",
  cancel: "Esc",
};

export const HOTKEY_ITEMS: readonly HotkeyItemMeta[] = [
  { key: "capture", label: "截图", scope: "全局", placeholder: "F1" },
  { key: "copy", label: "复制图片", scope: "截图 / 贴图", placeholder: "Ctrl+C" },
  { key: "save", label: "保存图片", scope: "截图 / 贴图", placeholder: "Ctrl+S" },
  { key: "pin", label: "贴图并 OCR", scope: "截图", placeholder: "Ctrl+T" },
  { key: "ocrCopy", label: "OCR 复制文字", scope: "截图 / 贴图", placeholder: "Shift+C" },
  { key: "undo", label: "撤销标注", scope: "截图", placeholder: "Ctrl+Z" },
  { key: "redo", label: "重做标注", scope: "截图", placeholder: "Ctrl+Y" },
  { key: "cancel", label: "取消 / 关闭", scope: "截图 / 贴图", placeholder: "Esc" },
];

const LOCAL_FIELDS: readonly HotkeyField[] = [
  "copy",
  "save",
  "pin",
  "ocrCopy",
  "undo",
  "redo",
  "cancel",
];

const MODIFIER_KEYS = new Set(["Control", "Shift", "Alt", "Meta", "OS"]);

/** 把单个主按键名称规整成统一格式（大小写无关）。 */
export function normalizeKeyName(token: string): string {
  const trimmed = token.trim();
  if (!trimmed) return "";
  const lower = trimmed.toLowerCase();
  if (lower === "esc" || lower === "escape") return "Esc";
  if (lower === "enter" || lower === "return") return "Enter";
  if (lower === "space" || lower === "spacebar" || trimmed === " ") return "Space";
  if (lower === "printscreen" || lower === "prtsc" || lower === "prtscr") return "PrintScreen";
  if (lower === "arrowup" || lower === "up") return "Up";
  if (lower === "arrowdown" || lower === "down") return "Down";
  if (lower === "arrowleft" || lower === "left") return "Left";
  if (lower === "arrowright" || lower === "right") return "Right";
  if (lower === "tab") return "Tab";
  if (lower === "backspace") return "Backspace";
  if (lower === "delete" || lower === "del") return "Delete";
  if (lower === "insert" || lower === "ins") return "Insert";
  if (lower === "home") return "Home";
  if (lower === "end") return "End";
  if (lower === "pageup" || lower === "pgup") return "PageUp";
  if (lower === "pagedown" || lower === "pgdn") return "PageDown";
  if (/^f([1-9]|1[0-9]|2[0-4])$/i.test(trimmed)) return trimmed.toUpperCase();
  if (trimmed.length === 1) return trimmed.toUpperCase();
  return trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
}

/** 解析快捷方式字符串；格式非法（缺主按键或含多个主按键）时返回 null。 */
export function parseShortcut(raw: string): ParsedShortcut | null {
  const parts = raw
    .split("+")
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length === 0) return null;

  let ctrl = false;
  let shift = false;
  let alt = false;
  let mainKey = "";

  for (const part of parts) {
    const lower = part.toLowerCase();
    if (
      lower === "ctrl" ||
      lower === "control" ||
      lower === "cmd" ||
      lower === "command" ||
      lower === "meta" ||
      lower === "commandorcontrol"
    ) {
      ctrl = true;
    } else if (lower === "shift") {
      shift = true;
    } else if (lower === "alt" || lower === "option") {
      alt = true;
    } else {
      if (mainKey) return null;
      mainKey = normalizeKeyName(part);
    }
  }

  if (!mainKey) return null;
  return { ctrl, shift, alt, key: mainKey };
}

function formatParsed(parsed: ParsedShortcut): string {
  const tokens: string[] = [];
  if (parsed.ctrl) tokens.push("Ctrl");
  if (parsed.shift) tokens.push("Shift");
  if (parsed.alt) tokens.push("Alt");
  tokens.push(parsed.key);
  return tokens.join("+");
}

/** 将快捷方式规整为标准展示文本；若无法解析则保留去首尾空格后的原串。 */
export function normalizeShortcut(raw: string): string {
  const parsed = parseShortcut(raw);
  return parsed ? formatParsed(parsed) : raw.trim();
}

/** 从键盘事件提取规整后的主按键名；纯修饰键返回 null。 */
export function keyFromEvent(event: KeyboardEvent): string | null {
  if (MODIFIER_KEYS.has(event.key)) return null;
  const code = event.code ?? "";
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (code === "NumpadEnter") return "Enter";
  if (code === "Space") return "Space";
  if (code === "PrintScreen") return "PrintScreen";
  const normalized = normalizeKeyName(event.key);
  return normalized || null;
}

/** 将键盘事件转换为快捷键字符串（如 Ctrl+S、Shift+C、F1）；仅按下修饰键时返回 null。 */
export function eventToShortcut(event: KeyboardEvent): string | null {
  const key = keyFromEvent(event);
  if (!key) return null;
  return formatParsed({
    ctrl: event.ctrlKey || event.metaKey,
    shift: event.shiftKey,
    alt: event.altKey,
    key,
  });
}

/** 判断键盘事件是否精确匹配指定快捷键。 */
export function matchesShortcut(event: KeyboardEvent, shortcut: string): boolean {
  const parsed = parseShortcut(shortcut);
  if (!parsed) return false;
  const key = keyFromEvent(event);
  if (!key || key !== parsed.key) return false;
  const ctrl = event.ctrlKey || event.metaKey;
  return ctrl === parsed.ctrl && event.shiftKey === parsed.shift && event.altKey === parsed.alt;
}

/** 判断快捷键配置是否为纯 Ctrl+C（不含 Shift/Alt），用于划选文字时放行原生复制。 */
export function isCtrlCShortcut(shortcut: string): boolean {
  const parsed = parseShortcut(shortcut);
  return Boolean(parsed && parsed.ctrl && !parsed.shift && !parsed.alt && parsed.key === "C");
}

/** 将不完整或旧版配置对象合并补全为完整的规范快捷键设置。 */
export function mergeHotkeys(raw?: Partial<HotkeySettings> | null): HotkeySettings {
  const pick = (value: string | undefined, fallback: string): string => {
    const trimmed = typeof value === "string" ? value.trim() : "";
    return trimmed ? normalizeShortcut(trimmed) : fallback;
  };
  return {
    capture: pick(raw?.capture, DEFAULT_HOTKEYS.capture),
    copy: pick(raw?.copy, DEFAULT_HOTKEYS.copy),
    save: pick(raw?.save, DEFAULT_HOTKEYS.save),
    pin: pick(raw?.pin, DEFAULT_HOTKEYS.pin),
    ocrCopy: pick(raw?.ocrCopy, DEFAULT_HOTKEYS.ocrCopy),
    undo: pick(raw?.undo, DEFAULT_HOTKEYS.undo),
    redo: pick(raw?.redo, DEFAULT_HOTKEYS.redo),
    cancel: pick(raw?.cancel, DEFAULT_HOTKEYS.cancel),
  };
}

/** 校验全部快捷键格式以及应用内快捷方式冲突，无误返回 null。 */
export function validateHotkeys(hotkeys: HotkeySettings): string | null {
  const labelOf = Object.fromEntries(HOTKEY_ITEMS.map((item) => [item.key, item.label])) as Record<
    HotkeyField,
    string
  >;

  for (const item of HOTKEY_ITEMS) {
    if (!parseShortcut(hotkeys[item.key])) {
      return `「${item.label}」快捷键格式无效（示例：${item.placeholder}）`;
    }
  }

  const seen = new Map<string, string>();
  for (const field of LOCAL_FIELDS) {
    const formatted = normalizeShortcut(hotkeys[field]);
    const existing = seen.get(formatted);
    if (existing) {
      return `「${existing}」与「${labelOf[field]}」快捷键冲突（${formatted}）`;
    }
    seen.set(formatted, labelOf[field]);
  }
  return null;
}

/** 从 settings.json 加载快捷键设置；在浏览器测试环境或异常时回退默认值。 */
export async function loadHotkeysFromStore(): Promise<HotkeySettings> {
  try {
    const store = await load("settings.json", { autoSave: false });
    const saved = await store.get<Partial<HotkeySettings>>("hotkeys");
    return mergeHotkeys(saved);
  } catch {
    return { ...DEFAULT_HOTKEYS };
  }
}
