import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import type { HotkeySettings } from "./hotkeys";
import type { ThemeMode } from "./theme";
import type { CheckTrigger, UpdateSnapshot } from "./updater";

export interface PhysRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface OcrLine {
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
  confidence: number;
}

export interface OcrResult {
  lines: OcrLine[];
  elapsedMs: number;
}

export interface TranslateResult {
  translated: string;
  sourceLang: string | null;
  backend: string;
}

export interface PinImageData {
  annotatedBase64: string;
  originalBase64: string;
  width: number;
  height: number;
}

export type CaptureAction = "copy" | "save" | "pin";

export interface MonitorRect {
  monitor: string;
  x: number;
  y: number;
  w: number;
  h: number;
  scale: number;
}

/** 新会话通知：`seq` 与本轮抓屏一致，附带屏幕物理尺寸、原点及全部屏幕矩形。 */
export interface CaptureStart {
  seq: number;
  width: number;
  height: number;
  scale: number;
  originX: number;
  originY: number;
  monitors: MonitorRect[];
  windows: PhysRect[];
}

/** 多屏选区同步通知：坐标为桌面物理像素。 */
export interface CaptureSelectionSync {
  seq: number;
  owner: string;
  rect: PhysRect | null;
  dragging: boolean;
  strokes?: unknown;
}

/** 遮罩隐藏后的内存释放通知。 */
export interface CaptureClear {
  seq: number;
}

/** 所有屏幕均完成 GPU 提交后的同帧揭示通知。 */
export interface CaptureReveal {
  seq: number;
}

/** 当前窗口 label；在浏览器里直接跑 dev server 时返回空串。 */
export function currentLabel(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "";
  }
}

/**
 * Rust 侧 `Rect` 是整数物理像素，而前端从鼠标事件算出的坐标是浮点
 * （`clientX * dpr`，例如 896.0000152587891）。直接传会触发
 * `invalid type: floating point ..., expected i64`，所以统一在 IPC 边界取整。
 */
function ipcRect(rect: PhysRect): PhysRect {
  return {
    x: Math.round(rect.x),
    y: Math.round(rect.y),
    w: Math.round(rect.w),
    h: Math.round(rect.h),
  };
}

export const api = {
  getCaptureMeta: (monitor: string) => invoke<CaptureStart>("get_capture_meta", { monitor }),
  // 坐标是桌面物理像素：后端按半开边界从本轮窗口快照里找目标，识别不了就返回空数组。
  getComponentChain: (seq: number, x: number, y: number) =>
    invoke<PhysRect[]>("get_component_chain", { seq, x: Math.round(x), y: Math.round(y) }),
  getCaptureRaw: async (
    monitor: string,
    seq: number,
    expectedBytes: number,
  ): Promise<ArrayBuffer> => {
    const deflate = typeof DecompressionStream !== "undefined";
    const bytes = await invoke<ArrayBuffer>("get_capture_raw", { monitor, seq, deflate });
    if (!deflate) return bytes;
    const pixels = new Response(bytes).body!.pipeThrough(new DecompressionStream("deflate"));
    const reader = pixels.getReader();
    const target = new Uint8Array(expectedBytes);
    let offset = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        target.set(value, offset);
        offset += value.byteLength;
      }
    } finally {
      reader.releaseLock();
    }
    if (offset !== expectedBytes) throw new Error("冻结图像素数据长度不匹配");
    return target.buffer;
  },
  overlayReady: (label: string, seq?: number) =>
    invoke<void>("overlay_ready", seq === undefined ? { label } : { label, seq }),
  syncCaptureSelection: (payload: CaptureSelectionSync) =>
    invoke<void>("sync_capture_selection", {
      payload: {
        ...payload,
        rect: payload.rect ? ipcRect(payload.rect) : null,
      },
    }),
  cancelCapture: () => invoke<void>("cancel_capture"),
  overlayBlanked: (seq: number, label: string) => invoke<void>("overlay_blanked", { seq, label }),
  finishCapture: (
    rect: PhysRect,
    pngBase64: string,
    overlayOnly: boolean,
    action: CaptureAction,
    savePath?: string,
  ) =>
    invoke<void>("finish_capture", {
      rect: ipcRect(rect),
      pngBase64,
      overlayOnly,
      action,
      savePath,
    }),
  writePng: (path: string, pngBase64: string) => invoke<void>("write_png", { path, pngBase64 }),
  ocrRegion: (rect: PhysRect) => invoke<OcrResult>("ocr_region", { rect: ipcRect(rect) }),
  ocrCopyRegion: (rect: PhysRect) => invoke<void>("ocr_copy_region", { rect: ipcRect(rect) }),
  ocrPin: (id: string) => invoke<OcrResult>("ocr_pin", { id }),
  ocrReady: () => invoke<boolean>("ocr_ready"),
  pinFromClipboard: () => invoke<void>("pin_from_clipboard"),
  getPinImage: (id: string) => invoke<PinImageData>("get_pin_image", { id }),
  copyPinImage: (id: string) => invoke<void>("copy_pin_image", { id }),
  savePinImage: (id: string, path: string) => invoke<void>("save_pin_image", { id, path }),
  pinPngBase64: (id: string) => invoke<string>("pin_png_base64", { id }),
  translateText: (text: string) => invoke<TranslateResult>("translate_text", { text }),
  openTranslateWindow: (anchorLabel: string, result: TranslateResult) =>
    invoke<void>("open_translate_window", { anchorLabel, result }),
  getTranslatePopup: () => invoke<TranslateResult | null>("get_translate_popup"),
  copyText: (text: string) => invoke<void>("copy_text", { text }),
  setHotkeys: (hotkeys: HotkeySettings) => invoke<HotkeySettings>("set_hotkeys", { hotkeys }),
  setTheme: (theme: ThemeMode) => invoke<ThemeMode>("set_theme", { theme }),
  getAutostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<boolean>("set_autostart", { enabled }),
  getUpdateState: () => invoke<UpdateSnapshot>("get_update_state"),
  setAutoCheckUpdate: (enabled: boolean) =>
    invoke<UpdateSnapshot>("set_auto_check_update", { enabled }),
  checkUpdate: (trigger: CheckTrigger) => invoke<UpdateSnapshot>("check_update", { trigger }),
  installUpdate: () => invoke<void>("install_update"),
};

/** 生成 `截图-YYYYMMDD-HHmmss` 形式的默认文件名。 */
export function screenshotFileName(now = new Date()): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `截图-${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
}
