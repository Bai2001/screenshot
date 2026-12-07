<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import AppIcon from "./AppIcon.vue";
import { api } from "../lib/ipc";
import { toast, toastError } from "../lib/toast";
import {
  calcDownloadPercent,
  formatBytes,
  formatLastChecked,
  formatVersion,
  type UpdateSnapshot,
} from "../lib/updater";

const emit = defineEmits<{
  (e: "version", version: string): void;
}>();

const snapshot = ref<UpdateSnapshot>({
  currentVersion: "",
  autoCheck: true,
  lastCheckedAt: null,
  status: { kind: "idle" },
});
const autoCheckBusy = ref(false);
const loaded = ref(false);

let disposed = false;
let unlistenState: UnlistenFn | null = null;

function applySnapshot(next: UpdateSnapshot): void {
  snapshot.value = next;
  if (next.currentVersion) {
    emit("version", next.currentVersion);
  }
}

const isChecking = computed(() => snapshot.value.status.kind === "checking");
const isDownloading = computed(() => snapshot.value.status.kind === "downloading");
const isInstalling = computed(() => snapshot.value.status.kind === "installing");
const isInFlight = computed(() => isChecking.value || isDownloading.value || isInstalling.value);

const showUpdatePanel = computed(() => {
  const kind = snapshot.value.status.kind;
  return kind === "available" || kind === "downloading" || kind === "installing";
});

const panelVersion = computed(() => {
  const status = snapshot.value.status;
  if (
    status.kind === "available" ||
    status.kind === "downloading" ||
    status.kind === "installing"
  ) {
    return formatVersion(status.version);
  }
  return "";
});

const availableNotes = computed(() => {
  const status = snapshot.value.status;
  return status.kind === "available" ? status.notes : null;
});

const downloadPercent = computed(() => {
  const status = snapshot.value.status;
  if (status.kind !== "downloading") return null;
  return calcDownloadPercent(status.downloaded, status.total);
});

const statusDescription = computed(() => {
  const { status, lastCheckedAt } = snapshot.value;
  switch (status.kind) {
    case "idle":
      return `上次检查：${formatLastChecked(lastCheckedAt)}`;
    case "checking":
      return "正在检查更新…";
    case "upToDate":
      return `已是最新版本 · 上次检查：${formatLastChecked(lastCheckedAt)}`;
    case "available":
      return `发现新版本 ${formatVersion(status.version)}`;
    case "downloading": {
      const pct = calcDownloadPercent(status.downloaded, status.total);
      const downloadedText = formatBytes(status.downloaded);
      if (status.total !== null && pct !== null) {
        return `正在下载 ${formatVersion(status.version)}（${pct}% · ${downloadedText} / ${formatBytes(status.total)}）`;
      }
      return `正在下载 ${formatVersion(status.version)}（已下载 ${downloadedText}）`;
    }
    case "installing":
      return "下载完成，正在启动安装程序…";
    case "error":
      return status.message;
  }
});

const installButtonLabel = computed(() => {
  if (isDownloading.value) return "正在下载…";
  if (isInstalling.value) return "正在安装…";
  return "下载并安装";
});

async function toggleAutoCheck(): Promise<void> {
  if (autoCheckBusy.value) return;
  const previous = snapshot.value.autoCheck;
  const next = !previous;
  autoCheckBusy.value = true;
  snapshot.value = { ...snapshot.value, autoCheck: next };
  try {
    const saved = await api.setAutoCheckUpdate(next);
    applySnapshot(saved);
    toast(saved.autoCheck ? "已开启自动检查更新" : "已关闭自动检查更新", "success");
  } catch (error) {
    snapshot.value = { ...snapshot.value, autoCheck: previous };
    toastError(error, "更新自动检查设置失败");
  } finally {
    autoCheckBusy.value = false;
  }
}

async function onManualCheck(): Promise<void> {
  if (isInFlight.value) return;
  try {
    const next = await api.checkUpdate("manual");
    applySnapshot(next);
    if (next.status.kind === "upToDate") {
      toast("当前已是最新版本", "success");
    } else if (next.status.kind === "available") {
      toast(`发现新版本 ${formatVersion(next.status.version)}`, "info");
    } else if (next.status.kind === "error") {
      toast(next.status.message, "error", 4600);
    }
  } catch (error) {
    toastError(error, "检查更新失败");
  }
}

async function onInstall(): Promise<void> {
  if (isDownloading.value || isInstalling.value) return;
  try {
    await api.installUpdate();
  } catch (error) {
    toastError(error, "更新失败");
  }
}

onMounted(async () => {
  try {
    const unlisten = await listen<UpdateSnapshot>("updater-state-changed", (event) => {
      applySnapshot(event.payload);
    });
    if (disposed) {
      unlisten();
      return;
    }
    unlistenState = unlisten;
  } catch {
    // 在非 Tauri 预览环境忽略事件订阅失败
  }

  try {
    const initial = await api.getUpdateState();
    if (disposed) return;
    applySnapshot(initial);
    loaded.value = true;
    void api
      .checkUpdate("settings_open")
      .then((next) => {
        if (!disposed) applySnapshot(next);
      })
      .catch(() => {});
  } catch {
    loaded.value = true;
  }
});

onBeforeUnmount(() => {
  disposed = true;
  unlistenState?.();
  unlistenState = null;
});
</script>

<template>
  <div class="group-card">
    <div class="setting-row">
      <div class="row-info">
        <div class="row-title">自动检查更新</div>
        <div class="row-desc">每天定时检查一次，打开设置时至少间隔 30 分钟</div>
      </div>
      <button
        type="button"
        role="switch"
        class="switch"
        :class="{ checked: snapshot.autoCheck }"
        :aria-checked="snapshot.autoCheck"
        aria-label="自动检查更新"
        :disabled="autoCheckBusy || !loaded"
        @click="toggleAutoCheck"
      >
        <span class="switch-thumb" />
      </button>
    </div>

    <div class="setting-row">
      <div class="row-info">
        <div class="title-line">
          <span class="row-title">软件更新</span>
          <span v-if="snapshot.currentVersion" class="version-badge">
            {{ formatVersion(snapshot.currentVersion) }}
          </span>
        </div>
        <div class="row-desc" :class="{ 'error-text': snapshot.status.kind === 'error' }">
          {{ statusDescription }}
        </div>
      </div>
      <button
        type="button"
        class="check-btn"
        :disabled="isInFlight || !loaded"
        @click="onManualCheck"
      >
        <AppIcon v-if="isChecking" name="spinner" :size="13" />
        <span>{{ isChecking ? "检查中…" : "检查更新" }}</span>
      </button>
    </div>

    <div v-if="showUpdatePanel" class="update-panel">
      <div class="update-head">
        <span class="update-title">新版本 {{ panelVersion }}</span>
        <span class="update-warn">更新将自动重启，请先保存桌面贴图</span>
      </div>

      <pre v-if="availableNotes" class="release-notes">{{ availableNotes }}</pre>

      <div v-if="isDownloading" class="progress-track" aria-label="下载进度">
        <div
          class="progress-fill"
          :class="{ indeterminate: downloadPercent === null }"
          :style="downloadPercent !== null ? { width: `${downloadPercent}%` } : undefined"
        />
      </div>

      <div class="update-actions">
        <button
          type="button"
          class="primary"
          :disabled="isDownloading || isInstalling"
          @click="onInstall"
        >
          {{ installButtonLabel }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.group-card {
  background: var(--panel);
  border: 1px solid var(--line);
  border-radius: 8px;
  overflow: hidden;
}

.setting-row {
  min-height: 52px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 10px 14px;
}

.setting-row + .setting-row {
  border-top: 1px solid var(--line-subtle);
}

.row-info {
  min-width: 0;
  flex: 1;
}

.title-line {
  display: flex;
  align-items: center;
  gap: 8px;
}

.row-title {
  font-size: 13px;
  font-weight: 500;
  color: var(--fg);
  white-space: nowrap;
}

.version-badge {
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 10.5px;
  color: var(--muted);
  background: var(--hover-bg);
  white-space: nowrap;
}

.row-desc {
  margin-top: 2px;
  font-size: 11.5px;
  color: var(--muted);
  word-break: break-word;
}

.row-desc.error-text {
  color: var(--danger-fg);
}

.switch {
  position: relative;
  flex-shrink: 0;
  width: 38px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: 11px;
  background: var(--switch-off);
  transition: background 140ms ease;
}

.switch:hover:not(:disabled) {
  background: var(--switch-off);
  border-color: transparent;
}

.switch.checked {
  background: var(--accent);
}

.switch.checked:hover:not(:disabled) {
  background: var(--accent);
}

.switch-thumb {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.25);
  transition: transform 140ms ease;
}

.switch.checked .switch-thumb {
  transform: translateX(16px);
}

.check-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  padding: 5px 12px;
  font-size: 12px;
}

.update-panel {
  border-top: 1px solid var(--line-subtle);
  padding: 12px 14px;
  background: var(--panel-2);
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.update-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.update-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--fg);
}

.update-warn {
  font-size: 11px;
  color: var(--muted);
}

.release-notes {
  margin: 0;
  padding: 8px 10px;
  max-height: 110px;
  overflow-y: auto;
  border-radius: 6px;
  border: 1px solid var(--line);
  background: var(--panel);
  color: var(--fg);
  font-family: inherit;
  font-size: 12px;
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-word;
  user-select: text;
  -webkit-user-select: text;
}

.release-notes::-webkit-scrollbar {
  width: 6px;
}

.release-notes::-webkit-scrollbar-thumb {
  background: var(--scrollbar-thumb);
  border-radius: 3px;
}

.progress-track {
  height: 6px;
  width: 100%;
  border-radius: 999px;
  background: var(--line);
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
  transition: width 120ms ease;
}

.progress-fill.indeterminate {
  width: 40%;
  animation: progress-slide 1.1s ease-in-out infinite;
}

@keyframes progress-slide {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(300%);
  }
}

.update-actions {
  display: flex;
  justify-content: flex-end;
}

.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
  padding: 5px 14px;
  font-size: 12.5px;
}
</style>
