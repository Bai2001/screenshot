<script setup lang="ts">
import { computed } from "vue";

import { COLOR_PRESETS, TOOL_PRESETS, WIDTH_PRESETS, type Tool } from "../lib/annotate";
import { DEFAULT_HOTKEYS, type HotkeySettings } from "../lib/hotkeys";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  tool: Tool | null;
  color: string;
  width: number;
  canUndo: boolean;
  canRedo: boolean;
  ocrBusy: boolean;
  ocrVisible: boolean;
  hasOcr: boolean;
  translating: boolean;
  busy: boolean;
  hotkeys?: HotkeySettings;
}>();

const hk = computed(() => props.hotkeys ?? DEFAULT_HOTKEYS);

const widthDotSize = (preset: number): number => {
  if (preset <= 2) return 4;
  if (preset <= 4) return 7;
  return 10;
};

const emit = defineEmits<{
  (event: "pick-tool", tool: Tool): void;
  (event: "pick-color", color: string): void;
  (event: "pick-width", width: number): void;
  (event: "toggle-ocr-visible"): void;
  (event: "undo"): void;
  (event: "redo"): void;
  (event: "ocr"): void;
  (event: "translate"): void;
  (event: "copy-text"): void;
  (event: "pin"): void;
  (event: "save"): void;
  (event: "copy"): void;
  (event: "cancel"): void;
}>();
</script>

<template>
  <div class="toolbar">
    <div class="row main-row">
      <button
        v-for="item in TOOL_PRESETS"
        :key="item.value"
        class="icon-btn"
        :class="{ active: props.tool === item.value }"
        :aria-pressed="props.tool === item.value"
        :title="props.tool === item.value ? `${item.label}（再次点击取消）` : item.label"
        :aria-label="item.label"
        @click="emit('pick-tool', item.value)"
      >
        <AppIcon :name="item.value" :size="16" />
      </button>

      <span class="divider" />

      <button
        class="icon-btn"
        :disabled="!props.canUndo"
        :title="`撤销（${hk.undo}）`"
        :aria-label="`撤销（${hk.undo}）`"
        @click="emit('undo')"
      >
        <AppIcon name="undo" :size="16" />
      </button>
      <button
        class="icon-btn"
        :disabled="!props.canRedo"
        :title="`重做（${hk.redo}）`"
        :aria-label="`重做（${hk.redo}）`"
        @click="emit('redo')"
      >
        <AppIcon name="redo" :size="16" />
      </button>

      <span class="divider" />

      <button
        class="icon-btn"
        :disabled="props.ocrBusy || props.translating || props.busy"
        :title="props.ocrBusy ? '正在识别文字…' : `OCR 识别文字（${hk.ocrCopy} 直接复制）`"
        :aria-label="props.ocrBusy ? '正在识别文字' : 'OCR 识别文字'"
        @click="emit('ocr')"
      >
        <AppIcon :name="props.ocrBusy ? 'spinner' : 'ocr'" :size="16" />
      </button>
      <button
        class="icon-btn"
        :disabled="props.translating || props.ocrBusy || props.busy"
        :title="props.translating ? '正在翻译…' : '翻译文字'"
        :aria-label="props.translating ? '正在翻译' : '翻译文字'"
        @click="emit('translate')"
      >
        <AppIcon :name="props.translating ? 'spinner' : 'translate'" :size="16" />
      </button>
      <button
        v-if="props.hasOcr"
        class="icon-btn"
        :class="{ softActive: props.ocrVisible }"
        :title="props.ocrVisible ? '隐藏文字层' : '显示文字层'"
        :aria-label="props.ocrVisible ? '隐藏文字层' : '显示文字层'"
        @click="emit('toggle-ocr-visible')"
      >
        <AppIcon :name="props.ocrVisible ? 'eye' : 'eye-off'" :size="16" />
      </button>
      <button
        v-if="props.hasOcr"
        class="icon-btn"
        title="复制全部识别文本"
        aria-label="复制全部识别文本"
        @click="emit('copy-text')"
      >
        <AppIcon name="copy-text" :size="16" />
      </button>

      <span class="divider" />

      <button
        class="icon-btn"
        :disabled="props.busy"
        :title="`贴图并 OCR（${hk.pin}）`"
        :aria-label="`贴图并 OCR（${hk.pin}）`"
        @click="emit('pin')"
      >
        <AppIcon name="pin" :size="16" />
      </button>
      <button
        class="icon-btn"
        :disabled="props.busy"
        :title="`保存（${hk.save}）`"
        :aria-label="`保存（${hk.save}）`"
        @click="emit('save')"
      >
        <AppIcon name="save" :size="16" />
      </button>
      <button
        class="icon-btn confirm"
        :disabled="props.busy"
        :title="`复制（${hk.copy} / Enter）`"
        :aria-label="`复制（${hk.copy} / Enter）`"
        @click="emit('copy')"
      >
        <AppIcon name="copy" :size="16" />
      </button>
      <button
        class="icon-btn cancel"
        :title="`取消（${hk.cancel}）`"
        :aria-label="`取消（${hk.cancel}）`"
        @click="emit('cancel')"
      >
        <AppIcon name="close" :size="16" />
      </button>
    </div>

    <div v-if="props.tool !== null" class="row sub-row">
      <div class="group">
        <button
          v-for="preset in COLOR_PRESETS"
          :key="preset"
          class="swatch-btn"
          :class="{ active: props.color === preset }"
          :title="`颜色 ${preset}`"
          :aria-label="`颜色 ${preset}`"
          @click="emit('pick-color', preset)"
        >
          <span class="swatch-dot" :style="{ background: preset }" />
        </button>
      </div>
      <span class="divider" />
      <div class="group">
        <button
          v-for="preset in WIDTH_PRESETS"
          :key="preset"
          class="width-btn"
          :class="{ active: props.width === preset }"
          :title="`线宽 ${preset}px`"
          :aria-label="`线宽 ${preset}px`"
          @click="emit('pick-width', preset)"
        >
          <span
            class="dot"
            :style="{ width: `${widthDotSize(preset)}px`, height: `${widthDotSize(preset)}px` }"
          />
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.toolbar {
  display: inline-flex;
  flex-direction: column;
  gap: 5px;
  padding: 6px 8px;
  background: var(--surface-float);
  border: 1px solid var(--line-float);
  border-radius: 10px;
  box-shadow: var(--shadow-float);
  backdrop-filter: blur(10px);
}

.row {
  display: flex;
  align-items: center;
  gap: 3px;
}

.sub-row {
  padding-top: 2px;
  border-top: 1px solid var(--line-subtle);
}

.group {
  display: flex;
  align-items: center;
  gap: 3px;
}

.divider {
  width: 1px;
  height: 16px;
  margin: 0 4px;
  background: var(--line-float);
}

.icon-btn {
  width: 30px;
  height: 30px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border-color: transparent;
  border-radius: 7px;
  color: var(--fg);
  transition:
    background 120ms ease,
    border-color 120ms ease,
    color 120ms ease,
    transform 80ms ease;
}

.icon-btn:hover:not(:disabled) {
  background: var(--hover-bg);
  border-color: transparent;
}

.icon-btn:active:not(:disabled) {
  transform: scale(0.95);
}

.icon-btn.active {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
}

.icon-btn.softActive {
  background: var(--accent-soft-bg);
  color: var(--accent-soft-fg);
}

.icon-btn.confirm {
  color: var(--confirm-fg);
}

.icon-btn.confirm:hover:not(:disabled) {
  background: var(--confirm-hover-bg);
  color: var(--confirm-hover-fg);
}

.icon-btn.cancel {
  color: var(--danger-fg);
}

.icon-btn.cancel:hover:not(:disabled) {
  background: var(--danger-hover-bg);
  color: var(--danger-hover-fg);
}

.swatch-btn,
.width-btn {
  width: 24px;
  height: 24px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border-color: transparent;
  border-radius: 6px;
}

.swatch-btn:hover:not(:disabled),
.width-btn:hover:not(:disabled) {
  background: var(--hover-bg);
  border-color: transparent;
}

.swatch-dot {
  width: 15px;
  height: 15px;
  border-radius: 50%;
  border: 1.5px solid var(--swatch-ring);
}

.swatch-btn.active {
  background: var(--hover-bg);
}

.swatch-btn.active .swatch-dot {
  border-color: var(--swatch-active-border);
  box-shadow: 0 0 0 1.5px var(--accent);
}

.width-btn.active {
  background: var(--accent-soft-bg);
}

.dot {
  display: block;
  border-radius: 50%;
  background: var(--fg);
}
</style>
