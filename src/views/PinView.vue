<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { PhysicalSize } from "@tauri-apps/api/dpi";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import AppIcon from "../components/AppIcon.vue";
import OcrTextLayer from "../components/OcrTextLayer.vue";
import { clampZoom } from "../lib/geometry";
import {
  DEFAULT_HOTKEYS,
  isCtrlCShortcut,
  loadHotkeysFromStore,
  matchesShortcut,
  type HotkeySettings,
} from "../lib/hotkeys";
import { api, currentLabel, screenshotFileName, type OcrLine } from "../lib/ipc";
import { toast, toastError } from "../lib/toast";

const win = getCurrentWindow();
const id = currentLabel().replace(/^pin-/, "");
/** 图片上方预留的工具栏带高度（CSS 像素），与 Rust 端 TOOLBAR_BAND_LOGICAL 一致。 */
const TOOLBAR_BAND = 38;
let unlistenScale: UnlistenFn | undefined;
let unlistenHotkeys: UnlistenFn | undefined;
let ocrPending: Promise<OcrLine[]> | null = null;
const hotkeys = ref<HotkeySettings>({ ...DEFAULT_HOTKEYS });

const src = ref("");
const phys = ref({ width: 0, height: 0 });
const zoom = ref(1);
const dpr = ref(window.devicePixelRatio || 1);
const hovering = ref(false);

const ocrLines = ref<OcrLine[]>([]);
const ocrBusy = ref(false);
const ocrVisible = ref(true);
const translating = ref(false);

const dprOf = (): number => (dpr.value > 0 ? dpr.value : 1);

const imageStyle = computed(() => ({
  width: `${(phys.value.width * zoom.value) / dprOf()}px`,
  height: `${(phys.value.height * zoom.value) / dprOf()}px`,
}));

async function syncWindowSize(): Promise<void> {
  if (phys.value.width <= 0 || phys.value.height <= 0) return;
  const width = Math.max(1, Math.round(phys.value.width * zoom.value));
  const height =
    Math.max(1, Math.round(phys.value.height * zoom.value)) + Math.round(TOOLBAR_BAND * dprOf());
  try {
    await win.setSize(new PhysicalSize(width, height));
  } catch (error) {
    toastError(error, "调整贴图尺寸失败");
  }
}

async function applyZoom(next: number): Promise<void> {
  zoom.value = clampZoom(next);
  await syncWindowSize();
}

function onWheel(event: WheelEvent): void {
  event.preventDefault();
  void applyZoom(event.deltaY < 0 ? zoom.value * 1.1 : zoom.value / 1.1);
}

async function close(): Promise<void> {
  await win.close();
}

async function copyImage(): Promise<void> {
  try {
    await api.copyPinImage(id);
    toast("已复制到剪贴板", "success");
  } catch (error) {
    toastError(error, "复制失败");
  }
}

async function saveImage(): Promise<void> {
  try {
    const path = await save({
      defaultPath: `${screenshotFileName()}.png`,
      filters: [{ name: "PNG 图片", extensions: ["png"] }],
    });
    if (!path) return;
    await api.savePinImage(id, path);
    toast(`已保存：${path}`, "success");
  } catch (error) {
    toastError(error, "保存失败");
  }
}

async function executeOcr(silent: boolean): Promise<OcrLine[]> {
  ocrBusy.value = true;
  try {
    // 引擎就绪才跳过提示；探测失败也不影响识别流程。
    const ready = await api.ocrReady().catch(() => true);
    if (!ready && !silent) toast("正在加载 OCR 模型（约 21MB），请稍候…", "info", 4200);
    const result = await api.ocrPin(id);
    ocrLines.value = result.lines;
    ocrVisible.value = true;
    if (result.lines.length === 0 && !silent) toast("未识别到文字", "info");
    return result.lines;
  } catch (error) {
    if (!silent) toastError(error, "OCR 识别失败");
    return [];
  } finally {
    ocrBusy.value = false;
    ocrPending = null;
  }
}

async function runOcr(silent = false): Promise<OcrLine[]> {
  if (ocrLines.value.length > 0) return ocrLines.value;
  if (ocrPending) return ocrPending;
  ocrPending = executeOcr(silent);
  return ocrPending;
}

async function runTranslate(): Promise<void> {
  if (translating.value || ocrBusy.value) return;
  const lines = await runOcr();
  if (lines.length === 0) return;
  translating.value = true;
  try {
    const result = await api.translateText(lines.map((line) => line.text).join("\n"));
    await api.openTranslateWindow(currentLabel(), result);
  } catch (error) {
    toastError(error, "翻译失败");
  } finally {
    translating.value = false;
  }
}

async function copyAllText(): Promise<void> {
  try {
    await api.copyText(ocrLines.value.map((line) => line.text).join("\n"));
    toast("已复制全部文本", "success");
  } catch (error) {
    toastError(error, "复制失败");
  }
}

async function ocrAndCopy(): Promise<void> {
  const lines = await runOcr(false);
  if (lines.length === 0) return;
  await copyAllText();
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.isComposing || event.keyCode === 229) return;
  const hk = hotkeys.value;
  if (matchesShortcut(event, hk.cancel)) {
    event.preventDefault();
    void close();
    return;
  }
  if (matchesShortcut(event, hk.ocrCopy)) {
    event.preventDefault();
    void ocrAndCopy();
    return;
  }
  if (matchesShortcut(event, hk.save)) {
    event.preventDefault();
    void saveImage();
    return;
  }
  if (matchesShortcut(event, hk.copy)) {
    if (isCtrlCShortcut(hk.copy) && window.getSelection()?.toString()) return;
    event.preventDefault();
    void copyImage();
  }
}

/** 贴图跨显示器拖动后 dpr 会变，重新读取并同步窗口物理尺寸。 */
function refreshDpr(): void {
  const next = window.devicePixelRatio || 1;
  if (Math.abs(next - dpr.value) > 0.001) {
    dpr.value = next;
    void syncWindowSize();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("resize", refreshDpr);
  void loadHotkeysFromStore().then((loaded) => {
    hotkeys.value = loaded;
  });
  unlistenHotkeys = await listen<HotkeySettings>("hotkeys-updated", (event) => {
    hotkeys.value = event.payload;
  });
  unlistenScale = await win.onScaleChanged(({ payload }) => {
    if (payload.scaleFactor > 0) dpr.value = payload.scaleFactor;
    void syncWindowSize();
  });
  try {
    const image = await api.getPinImage(id);
    phys.value = { width: image.width, height: image.height };
    dpr.value = window.devicePixelRatio || 1;
    src.value = `data:image/png;base64,${image.annotatedBase64}`;
    await syncWindowSize();
    await api.overlayReady(currentLabel());
    // 贴图显示后静默在后台自动执行 OCR，不弹窗打扰。
    void runOcr(true);
  } catch (error) {
    toastError(error, "加载贴图失败");
    await close();
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  window.removeEventListener("resize", refreshDpr);
  unlistenHotkeys?.();
  unlistenScale?.();
});
</script>

<template>
  <div
    class="pin"
    @wheel.prevent="onWheel"
    @pointerenter="hovering = true"
    @pointerleave="hovering = false"
  >
    <div class="drag-area" data-tauri-drag-region>
      <div class="shot-wrap" :style="{ top: `${TOOLBAR_BAND}px` }">
        <img
          class="shot"
          :src="src"
          :style="imageStyle"
          alt=""
          draggable="false"
          @dragstart.prevent
        />

        <OcrTextLayer
          v-if="ocrLines.length > 0 && ocrVisible"
          :lines="ocrLines"
          :origin="{ x: 0, y: 0, w: phys.width, h: phys.height }"
          :dpr="dpr"
          :zoom="zoom"
        />
      </div>
    </div>

    <div v-if="hovering" class="bar">
      <button
        class="icon-btn"
        :disabled="ocrBusy || translating"
        :title="ocrBusy ? '正在识别文字…' : `OCR 识别文字（${hotkeys.ocrCopy} 直接复制）`"
        :aria-label="ocrBusy ? '正在识别文字' : 'OCR 识别文字'"
        @click="runOcr()"
      >
        <AppIcon :name="ocrBusy ? 'spinner' : 'ocr'" :size="15" />
      </button>
      <button
        class="icon-btn"
        :disabled="translating || ocrBusy"
        :title="translating ? '正在翻译…' : '翻译文字'"
        :aria-label="translating ? '正在翻译' : '翻译文字'"
        @click="runTranslate"
      >
        <AppIcon :name="translating ? 'spinner' : 'translate'" :size="15" />
      </button>
      <button
        v-if="ocrLines.length > 0"
        class="icon-btn"
        :class="{ softActive: ocrVisible }"
        :title="ocrVisible ? '隐藏文字层' : '显示文字层'"
        :aria-label="ocrVisible ? '隐藏文字层' : '显示文字层'"
        @click="ocrVisible = !ocrVisible"
      >
        <AppIcon :name="ocrVisible ? 'eye' : 'eye-off'" :size="15" />
      </button>
      <button
        v-if="ocrLines.length > 0"
        class="icon-btn"
        title="复制全部文本"
        aria-label="复制全部文本"
        @click="copyAllText"
      >
        <AppIcon name="copy-text" :size="15" />
      </button>
      <span class="divider" />
      <button
        class="icon-btn"
        :title="`复制图片（${hotkeys.copy}）`"
        :aria-label="`复制图片（${hotkeys.copy}）`"
        @click="copyImage"
      >
        <AppIcon name="copy" :size="15" />
      </button>
      <button
        class="icon-btn"
        :title="`保存图片（${hotkeys.save}）`"
        :aria-label="`保存图片（${hotkeys.save}）`"
        @click="saveImage"
      >
        <AppIcon name="save" :size="15" />
      </button>
      <button
        class="icon-btn close"
        :title="`关闭（${hotkeys.cancel}）`"
        :aria-label="`关闭（${hotkeys.cancel}）`"
        @click="close"
      >
        <AppIcon name="close" :size="15" />
      </button>
    </div>

    <div class="zoom">{{ Math.round(zoom * 100) }}%</div>
  </div>
</template>

<style scoped>
.pin {
  position: fixed;
  inset: 0;
  overflow: hidden;
  background: transparent;
}

.shot-wrap {
  position: absolute;
  left: 0;
  right: 0;
  pointer-events: none;
}

.shot-wrap::after {
  content: "";
  position: absolute;
  inset: 0;
  z-index: 15;
  box-sizing: border-box;
  pointer-events: none;
  border: 2px solid #2f80ed;
  box-shadow:
    inset 0 0 0 1px rgba(255, 255, 255, 0.72),
    inset 0 0 8px rgba(47, 128, 237, 0.35);
  transition:
    border-color 120ms ease,
    box-shadow 120ms ease;
}

.pin:hover .shot-wrap::after {
  border-color: #4c9aff;
  box-shadow:
    inset 0 0 0 1px rgba(255, 255, 255, 0.85),
    inset 0 0 10px rgba(76, 154, 255, 0.45);
}

.drag-area {
  position: absolute;
  inset: 0;
}

.shot {
  display: block;
  user-select: none;
  pointer-events: none;
}

.bar {
  position: absolute;
  top: 1px;
  right: 1px;
  z-index: 30;
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 4px;
  border-radius: 9px;
  background: var(--surface-float);
  border: 1px solid var(--line-float);
  box-shadow: var(--shadow-sm);
  backdrop-filter: blur(8px);
}

.bar .divider {
  width: 1px;
  height: 15px;
  margin: 0 3px;
  background: var(--line-float);
}

.bar .icon-btn {
  width: 26px;
  height: 26px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border-color: transparent;
  border-radius: 6px;
  color: var(--fg);
}

.bar .icon-btn:hover:not(:disabled) {
  background: var(--hover-bg);
  border-color: transparent;
}

.bar .icon-btn.softActive {
  background: var(--accent-soft-bg);
  color: var(--accent-soft-fg);
}

.bar .close {
  color: var(--danger-fg);
}

.bar .close:hover:not(:disabled) {
  background: var(--danger-hover-bg);
  color: var(--danger-hover-fg);
}

.zoom {
  position: absolute;
  left: 4px;
  top: 9px;
  z-index: 20;
  padding: 2px 6px;
  border-radius: 6px;
  font-size: 11px;
  color: var(--muted);
  background: var(--surface-badge);
  border: 1px solid var(--line-subtle);
  pointer-events: none;
}
</style>
