<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from "vue";

import ToastHost from "./components/ToastHost.vue";
import { currentLabel } from "./lib/ipc";
import { initThemeSync } from "./lib/theme";
import CaptureOverlay from "./views/CaptureOverlay.vue";
import PinView from "./views/PinView.vue";
import SettingsView from "./views/SettingsView.vue";
import TranslateView from "./views/TranslateView.vue";

const label = currentLabel();
let stopThemeSync: (() => void) | undefined;

onMounted(() => {
  stopThemeSync = initThemeSync();
});

onBeforeUnmount(() => {
  stopThemeSync?.();
});

const view = computed(() => {
  if (label.startsWith("capture-")) return CaptureOverlay;
  if (label.startsWith("pin-")) return PinView;
  if (label === "settings") return SettingsView;
  if (label === "translate") return TranslateView;
  return null;
});
</script>

<template>
  <component :is="view" v-if="view" />
  <!-- 截图遮罩窗自己渲染 toast：常驻模式下窗口一直显示，App 级的 toast 会浮在桌面上
       并被下一次快路径截图抓进图里。放进 .overlay 内才随透明度一起隐藏。 -->
  <ToastHost v-if="!label.startsWith('capture-')" />
</template>
