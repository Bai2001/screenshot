<script setup lang="ts">
import { toastState } from "../lib/toast";
</script>

<template>
  <div class="toast-host">
    <div v-for="item in toastState.items" :key="item.id" class="toast" :class="item.kind">
      {{ item.text }}
    </div>
  </div>
</template>

<style scoped>
.toast-host {
  position: fixed;
  left: 50%;
  bottom: 32px;
  transform: translateX(-50%);
  display: flex;
  flex-direction: column;
  gap: 8px;
  align-items: center;
  z-index: 9999;
  pointer-events: none;
}

.toast {
  max-width: min(560px, 82vw);
  padding: 8px 14px;
  border-radius: 8px;
  background: var(--surface-float-strong);
  border: 1px solid var(--line);
  color: var(--fg);
  font-size: 13px;
  line-height: 1.5;
  box-shadow: var(--shadow-float);
  word-break: break-all;
}

.toast.success {
  border-color: var(--ok);
}

.toast.error {
  border-color: var(--danger);
  color: var(--toast-error-fg);
}
</style>
