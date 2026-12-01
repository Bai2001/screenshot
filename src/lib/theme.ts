import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { load } from "@tauri-apps/plugin-store";

export type ThemeMode = "system" | "light" | "dark";

export const DEFAULT_THEME: ThemeMode = "system";

export const THEME_OPTIONS: readonly { value: ThemeMode; label: string }[] = [
  { value: "system", label: "跟随系统" },
  { value: "light", label: "浅色" },
  { value: "dark", label: "深色" },
];

const STORAGE_KEY = "color-scheme";

export function normalizeTheme(raw: unknown): ThemeMode {
  if (typeof raw !== "string") return DEFAULT_THEME;
  const trimmed = raw.trim().toLowerCase();
  if (trimmed === "light") return "light";
  if (trimmed === "dark") return "dark";
  return DEFAULT_THEME;
}

export function resolveEffectiveTheme(
  mode: ThemeMode,
  systemPrefersDark: boolean,
): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  return systemPrefersDark ? "dark" : "light";
}

/** 将主题写入文档 `<meta name="color-scheme">`、根元素属性与 localStorage（防刷新闪烁）。 */
export function applyTheme(mode: ThemeMode): void {
  const normalized = normalizeTheme(mode);
  const content = normalized === "system" ? "light dark" : normalized;

  if (typeof document !== "undefined") {
    const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
    if (meta) meta.content = content;
    document.documentElement.dataset.theme = normalized;
  }

  if (typeof localStorage !== "undefined") {
    try {
      if (normalized === "system") localStorage.removeItem(STORAGE_KEY);
      else localStorage.setItem(STORAGE_KEY, normalized);
    } catch {
      // 忽略受限 WebView 禁用 localStorage 的情况
    }
  }
}

export async function loadThemeFromStore(): Promise<ThemeMode> {
  try {
    const store = await load("settings.json", { autoSave: false });
    const saved = await store.get<unknown>("theme");
    return normalizeTheme(saved);
  } catch {
    return DEFAULT_THEME;
  }
}

/** 挂载全局主题同步：拉取持久化配置并监听其它窗口的实时切换。 */
export function initThemeSync(): () => void {
  let active = true;
  let unlistenTheme: UnlistenFn | undefined;

  void loadThemeFromStore().then((mode) => {
    if (active) applyTheme(mode);
  });

  const onStorage = (event: StorageEvent) => {
    if (event.key === STORAGE_KEY) {
      applyTheme(normalizeTheme(event.newValue));
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("storage", onStorage);
  }

  void listen<string>("theme-updated", (event) => {
    if (active) applyTheme(normalizeTheme(event.payload));
  })
    .then((fn) => {
      if (active) unlistenTheme = fn;
      else fn();
    })
    .catch(() => {});

  return () => {
    active = false;
    if (typeof window !== "undefined") {
      window.removeEventListener("storage", onStorage);
    }
    unlistenTheme?.();
  };
}
