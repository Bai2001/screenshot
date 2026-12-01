<script setup lang="ts">
import { nextTick, onMounted, ref, watch } from "vue";

import type { PhysRect } from "../lib/geometry";
import type { OcrLine } from "../lib/ipc";

const props = defineProps<{
  lines: OcrLine[];
  /** 文字层原点（物理像素），capture 为选区、贴图为图片左上角。 */
  origin: PhysRect;
  dpr: number;
  /** 贴图缩放比例（默认 1）。 */
  zoom?: number;
}>();

const boxEl = ref<HTMLDivElement | null>(null);

function factorOf(): number {
  const d = props.dpr > 0 ? props.dpr : 1;
  const z = props.zoom && props.zoom > 0 ? props.zoom : 1;
  return z / d;
}

function fitLines(): void {
  const box = boxEl.value;
  if (!box) return;
  const factor = factorOf();
  for (const el of box.querySelectorAll<HTMLElement>(".ocr-line")) {
    const targetWidth = Number(el.dataset.w ?? "0") * factor;
    const naturalWidth = el.scrollWidth;
    el.style.transform =
      targetWidth > 0 && naturalWidth > 0 ? `scaleX(${targetWidth / naturalWidth})` : "";
  }
}

onMounted(() => {
  requestAnimationFrame(fitLines);
});

watch(
  () => [props.lines, props.dpr, props.zoom] as const,
  async () => {
    await nextTick();
    requestAnimationFrame(fitLines);
  },
);
</script>

<template>
  <div
    ref="boxEl"
    class="ocr-layer"
    :style="{
      left: `${origin.x * factorOf()}px`,
      top: `${origin.y * factorOf()}px`,
      width: `${origin.w * factorOf()}px`,
      height: `${origin.h * factorOf()}px`,
    }"
  >
    <span
      v-for="(line, index) in lines"
      :key="index"
      class="ocr-line"
      :data-w="line.w"
      :style="{
        left: `${line.x * factorOf()}px`,
        top: `${line.y * factorOf()}px`,
        fontSize: `${Math.max(7, line.h * 0.82 * factorOf())}px`,
      }"
      >{{ line.text }}</span
    >
  </div>
</template>

<style scoped>
.ocr-layer {
  position: absolute;
  z-index: 5;
  pointer-events: none;
}

.ocr-line {
  position: absolute;
  display: inline-block;
  white-space: pre;
  color: transparent;
  line-height: 1;
  transform-origin: left top;
  pointer-events: auto;
  user-select: text;
  -webkit-user-select: text;
  cursor: text;
}

.ocr-line::selection {
  background: rgba(47, 128, 237, 0.45);
  color: transparent;
}
</style>
