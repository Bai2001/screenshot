<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";

import {
  LOUPE_HEIGHT,
  LOUPE_WIDTH,
  colorFormatLabel,
  formatColor,
  placeLoupeNearCursor,
  type ColorFormat,
  type RgbColor,
} from "../lib/color";

const COLS = 17;
const ROWS = 11;
const RX = 8;
const RY = 5;
const CELL = 12;
const CANVAS_W = COLS * CELL; // 204
const CANVAS_H = ROWS * CELL; // 132

const props = defineProps<{
  source: HTMLCanvasElement | null;
  localX: number;
  localY: number;
  clientX: number;
  clientY: number;
  color: RgbColor;
  format: ColorFormat;
  viewW: number;
  viewH: number;
  dpr: number;
}>();

const zoomCanvasEl = ref<HTMLCanvasElement | null>(null);

const formattedValue = computed(() => formatColor(props.color, props.format));
const formatBadge = computed(() => colorFormatLabel(props.format));
const swatchStyle = computed(() => ({
  backgroundColor: `rgb(${props.color.r}, ${props.color.g}, ${props.color.b})`,
}));

const rootStyle = computed(() => {
  const { left, top } = placeLoupeNearCursor(
    props.clientX,
    props.clientY,
    LOUPE_WIDTH,
    LOUPE_HEIGHT,
    props.viewW,
    props.viewH,
  );
  return {
    transform: `translate3d(${left}px, ${top}px, 0)`,
    width: `${LOUPE_WIDTH}px`,
  };
});

function drawLoupe(): void {
  const canvas = zoomCanvasEl.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) return;

  const scale = Math.max(1, props.dpr || 1);
  const targetW = Math.round(CANVAS_W * scale);
  const targetH = Math.round(CANVAS_H * scale);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
  }

  ctx.setTransform(scale, 0, 0, scale, 0, 0);
  ctx.imageSmoothingEnabled = false;

  // 屏幕边缘越界区统一底色，避免拉伸或闪烁。
  ctx.fillStyle = "#111318";
  ctx.fillRect(0, 0, CANVAS_W, CANVAS_H);

  const src = props.source;
  if (src && src.width > 0 && src.height > 0) {
    const startX = props.localX - RX;
    const startY = props.localY - RY;
    const sx = Math.max(0, startX);
    const sy = Math.max(0, startY);
    const ex = Math.min(src.width, startX + COLS);
    const ey = Math.min(src.height, startY + ROWS);
    const sw = ex - sx;
    const sh = ey - sy;
    if (sw > 0 && sh > 0) {
      const dx = (sx - startX) * CELL;
      const dy = (sy - startY) * CELL;
      ctx.drawImage(src, sx, sy, sw, sh, dx, dy, sw * CELL, sh * CELL);
    }
  }

  // 十字方向微弱引导带，增强中心像素定位感。
  ctx.fillStyle = "rgba(47, 128, 237, 0.22)";
  ctx.fillRect(RX * CELL, 0, CELL, RY * CELL);
  ctx.fillRect(RX * CELL, (RY + 1) * CELL, CELL, (ROWS - RY - 1) * CELL);
  ctx.fillRect(0, RY * CELL, RX * CELL, CELL);
  ctx.fillRect((RX + 1) * CELL, RY * CELL, (COLS - RX - 1) * CELL, CELL);

  // 细像素网格线（显式 rgba，避免 Canvas 解析 light-dark() 失效）。
  ctx.strokeStyle = "rgba(128, 128, 128, 0.22)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let c = 1; c < COLS; c++) {
    const x = c * CELL + 0.5;
    ctx.moveTo(x, 0);
    ctx.lineTo(x, CANVAS_H);
  }
  for (let r = 1; r < ROWS; r++) {
    const y = r * CELL + 0.5;
    ctx.moveTo(0, y);
    ctx.lineTo(CANVAS_W, y);
  }
  ctx.stroke();

  // 中心取样格：外黑内白双层框，在纯黑与纯白底色上均清晰可见。
  const cx = RX * CELL;
  const cy = RY * CELL;
  ctx.strokeStyle = "rgba(0, 0, 0, 0.85)";
  ctx.lineWidth = 2;
  ctx.strokeRect(cx + 0.5, cy + 0.5, CELL - 1, CELL - 1);

  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 1;
  ctx.strokeRect(cx + 1.5, cy + 1.5, CELL - 3, CELL - 3);
}

onMounted(drawLoupe);
watch(() => [props.source, props.localX, props.localY, props.dpr], drawLoupe);
</script>

<template>
  <div class="color-loupe" :style="rootStyle" aria-hidden="true">
    <canvas
      ref="zoomCanvasEl"
      class="zoom-canvas"
      :style="{ width: `${CANVAS_W}px`, height: `${CANVAS_H}px` }"
    />
    <div class="info">
      <div class="value-row">
        <span class="swatch" :style="swatchStyle" />
        <span class="code">{{ formattedValue }}</span>
        <span class="badge">{{ formatBadge }}</span>
      </div>
      <div class="meta-row">
        <span class="coords">{{ localX }}, {{ localY }}</span>
        <span class="shortcut-hint">C 复制 · Alt 切换</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.color-loupe {
  position: absolute;
  left: 0;
  top: 0;
  z-index: 25;
  pointer-events: none;
  user-select: none;
  overflow: hidden;
  border-radius: 10px;
  border: 1px solid var(--line-float);
  background: var(--surface-float-strong);
  box-shadow: var(--shadow-float);
  color: var(--fg);
  will-change: transform;
}

.zoom-canvas {
  display: block;
  border-bottom: 1px solid var(--line-float);
}

.info {
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding: 8px 10px;
}

.value-row {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}

.swatch {
  width: 14px;
  height: 14px;
  border-radius: 4px;
  flex: none;
  box-shadow: inset 0 0 0 1px var(--swatch-ring);
}

.code {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: "Cascadia Mono", "Consolas", ui-monospace, monospace;
  font-size: 12px;
  font-weight: 600;
  color: var(--fg);
  font-variant-numeric: tabular-nums;
}

.badge {
  flex: none;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--accent-soft-bg);
  color: var(--accent-soft-fg);
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.4px;
  line-height: 1.4;
}

.meta-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 11px;
  color: var(--muted);
  line-height: 1.2;
}

.coords {
  font-family: "Cascadia Mono", "Consolas", ui-monospace, monospace;
  font-variant-numeric: tabular-nums;
}

.shortcut-hint {
  white-space: nowrap;
}
</style>
