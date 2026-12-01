<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import AppIcon from "../components/AppIcon.vue";
import {
  DEFAULT_HOTKEYS,
  isCtrlCShortcut,
  loadHotkeysFromStore,
  matchesShortcut,
  type HotkeySettings,
} from "../lib/hotkeys";
import { api, currentLabel, type TranslateResult } from "../lib/ipc";
import { toast, toastError } from "../lib/toast";

const win = getCurrentWindow();
const result = ref<TranslateResult | null>(null);
const hotkeys = ref<HotkeySettings>({ ...DEFAULT_HOTKEYS });

let unlistenUpdate: UnlistenFn | undefined;
let unlistenHotkeys: UnlistenFn | undefined;

const backendLabel = computed(() =>
  result.value?.backend === "openai" ? "OpenAI 兼容" : "Google 免费接口",
);

async function copyTranslation(): Promise<void> {
  const text = result.value?.translated;
  if (!text) return;
  try {
    await api.copyText(text);
    toast("译文已复制", "success");
  } catch (error) {
    toastError(error, "复制失败");
  }
}

async function close(): Promise<void> {
  await win.close();
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.isComposing || event.keyCode === 229) return;
  const hk = hotkeys.value;
  if (matchesShortcut(event, hk.cancel)) {
    event.preventDefault();
    void close();
    return;
  }
  if (matchesShortcut(event, hk.copy)) {
    if (isCtrlCShortcut(hk.copy) && window.getSelection()?.toString()) return;
    event.preventDefault();
    void copyTranslation();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", onKeyDown);
  void loadHotkeysFromStore().then((loaded) => {
    hotkeys.value = loaded;
  });
  unlistenHotkeys = await listen<HotkeySettings>("hotkeys-updated", (event) => {
    hotkeys.value = event.payload;
  });

  const current = getCurrentWebviewWindow();
  unlistenUpdate = await current.listen<TranslateResult>("translate-popup-update", (event) => {
    result.value = event.payload;
  });

  try {
    result.value = await api.getTranslatePopup();
  } catch (error) {
    toastError(error, "读取翻译结果失败");
  } finally {
    await api.overlayReady(currentLabel()).catch(() => {});
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeyDown);
  unlistenUpdate?.();
  unlistenHotkeys?.();
});
</script>

<template>
  <div class="translate-win">
    <div class="header" data-tauri-drag-region>
      <span class="title">翻译 · {{ backendLabel }}</span>
      <span v-if="result?.sourceLang" class="tag">源语言 {{ result.sourceLang }}</span>
      <span class="spacer" data-tauri-drag-region />
      <button
        class="icon-btn"
        :disabled="!result?.translated"
        :title="`复制译文（${hotkeys.copy}）`"
        :aria-label="`复制译文（${hotkeys.copy}）`"
        @pointerdown.stop
        @click="copyTranslation"
      >
        <AppIcon name="copy" :size="15" />
      </button>
      <button
        class="icon-btn close"
        :title="`关闭（${hotkeys.cancel}）`"
        :aria-label="`关闭（${hotkeys.cancel}）`"
        @pointerdown.stop
        @click="close"
      >
        <AppIcon name="close" :size="15" />
      </button>
    </div>

    <div class="body">
      <template v-if="result?.translated">{{ result.translated }}</template>
      <span v-else class="empty">暂无翻译内容</span>
    </div>
  </div>
</template>

<style scoped>
.translate-win {
  height: 100vh;
  display: flex;
  flex-direction: column;
  background: var(--bg);
  border: 1px solid var(--line-float);
  overflow: hidden;
}

.header {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 10px;
  background: var(--panel-2);
  border-bottom: 1px solid var(--line);
  cursor: move;
}

.title {
  font-size: 13px;
  font-weight: 600;
  pointer-events: none;
}

.tag {
  font-size: 12px;
  color: var(--muted);
  pointer-events: none;
}

.spacer {
  flex: 1;
}

.icon-btn {
  width: 26px;
  height: 26px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border-color: transparent;
  border-radius: 6px;
}

.icon-btn:hover:not(:disabled) {
  background: var(--hover-bg);
  border-color: transparent;
}

.icon-btn.close {
  color: var(--danger-fg);
}

.icon-btn.close:hover:not(:disabled) {
  background: var(--danger-hover-bg);
  color: var(--danger-hover-fg);
}

.body {
  flex: 1;
  min-height: 0;
  padding: 12px 14px;
  font-size: 14px;
  line-height: 1.65;
  white-space: pre-wrap;
  word-break: break-word;
  overflow-y: auto;
  user-select: text;
  -webkit-user-select: text;
}

.body::-webkit-scrollbar {
  width: 6px;
}

.body::-webkit-scrollbar-thumb {
  background: var(--scrollbar-thumb);
  border-radius: 3px;
}

.body::-webkit-scrollbar-thumb:hover {
  background: var(--scrollbar-thumb-hover);
}

.empty {
  color: var(--muted);
  font-size: 13px;
}
</style>
