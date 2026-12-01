<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

import { placePanelNearAnchor, type PhysRect } from "../lib/geometry";
import type { TranslateResult } from "../lib/ipc";
import { api } from "../lib/ipc";
import { toast, toastError } from "../lib/toast";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{
  result: TranslateResult;
  loading: boolean;
  anchor?: (PhysRect & { toolbarBelow: boolean }) | null;
}>();

const emit = defineEmits<{ (event: "close"): void }>();

const panelEl = ref<HTMLDivElement | null>(null);
const userDragged = ref(false);
let dragging: { dx: number; dy: number } | null = null;
let rafId = 0;

function viewportSize(): { viewW: number; viewH: number } {
  const host = panelEl.value?.offsetParent as HTMLElement | null;
  return {
    viewW: host?.clientWidth || window.innerWidth,
    viewH: host?.clientHeight || window.innerHeight,
  };
}

function computePos(): { x: number; y: number } {
  const { viewW, viewH } = viewportSize();
  const panelW = panelEl.value?.offsetWidth || Math.min(420, Math.round(viewW * 0.62));
  const panelH = panelEl.value?.offsetHeight || Math.min(260, Math.round(viewH * 0.46));
  if (!props.anchor) {
    return {
      x: Math.max(12, Math.round((viewW - panelW) / 2)),
      y: Math.max(12, Math.round(viewH * 0.2)),
    };
  }
  return placePanelNearAnchor({
    anchor: props.anchor,
    panelW,
    panelH,
    viewW,
    viewH,
    toolbarBelow: props.anchor.toolbarBelow,
  });
}

const pos = ref(computePos());

const backendLabel = computed(() =>
  props.result.backend === "openai" ? "OpenAI 兼容" : "Google 免费接口",
);

function reposition(): void {
  pos.value = computePos();
}

onMounted(async () => {
  reposition();
  await nextTick();
  if (!userDragged.value) reposition();
  rafId = requestAnimationFrame(() => {
    rafId = 0;
    if (!userDragged.value) reposition();
  });
});

watch(
  () =>
    [
      props.anchor?.x,
      props.anchor?.y,
      props.anchor?.w,
      props.anchor?.h,
      props.anchor?.toolbarBelow,
      props.result.translated,
    ] as const,
  async () => {
    if (userDragged.value) return;
    await nextTick();
    if (!userDragged.value) reposition();
  },
);

function stopDrag(): void {
  dragging = null;
  window.removeEventListener("pointermove", onPointerMove);
  window.removeEventListener("pointerup", stopDrag);
  window.removeEventListener("pointercancel", stopDrag);
}

function onPointerDown(event: PointerEvent): void {
  if (event.button !== 0) return;
  stopDrag();
  userDragged.value = true;
  dragging = { dx: event.clientX - pos.value.x, dy: event.clientY - pos.value.y };
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", stopDrag, { once: true });
  window.addEventListener("pointercancel", stopDrag, { once: true });
}

function onPointerMove(event: PointerEvent): void {
  if (!dragging) return;
  const { viewW, viewH } = viewportSize();
  pos.value = {
    x: Math.max(0, Math.min(viewW - 120, event.clientX - dragging.dx)),
    y: Math.max(0, Math.min(viewH - 60, event.clientY - dragging.dy)),
  };
}

onBeforeUnmount(() => {
  if (rafId !== 0) cancelAnimationFrame(rafId);
  stopDrag();
});

async function copyTranslation(): Promise<void> {
  try {
    await api.copyText(props.result.translated);
    toast("译文已复制", "success");
  } catch (error) {
    toastError(error, "复制失败");
  }
}
</script>

<template>
  <div ref="panelEl" class="panel" :style="{ left: `${pos.x}px`, top: `${pos.y}px` }" @wheel.stop>
    <div class="header" @pointerdown="onPointerDown">
      <span class="title">翻译 · {{ backendLabel }}</span>
      <span v-if="result.sourceLang" class="tag">源语言 {{ result.sourceLang }}</span>
      <span v-if="loading" class="tag">翻译中…</span>
      <span class="spacer" />
      <button
        class="icon-btn"
        title="复制译文"
        aria-label="复制译文"
        @pointerdown.stop
        @click="copyTranslation"
      >
        <AppIcon name="copy" :size="14" />
      </button>
      <button
        class="icon-btn"
        title="关闭"
        aria-label="关闭"
        @pointerdown.stop
        @click="emit('close')"
      >
        <AppIcon name="close" :size="14" />
      </button>
    </div>
    <div class="body">{{ result.translated }}</div>
  </div>
</template>

<style scoped>
.panel {
  position: absolute;
  z-index: 20;
  width: min(420px, 62vw);
  max-height: 46vh;
  display: flex;
  flex-direction: column;
  cursor: default;
  background: var(--surface-float-strong);
  border: 1px solid var(--line);
  border-radius: 10px;
  box-shadow: var(--shadow-float);
  overflow: hidden;
}

.header {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 10px;
  background: var(--panel-2);
  cursor: move;
  border-bottom: 1px solid var(--line);
}

.title {
  font-size: 13px;
  font-weight: 600;
}

.tag {
  font-size: 12px;
  color: var(--muted);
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

.body {
  padding: 10px 12px;
  font-size: 14px;
  line-height: 1.6;
  white-space: pre-wrap;
  overflow: auto;
  cursor: text;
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
</style>
