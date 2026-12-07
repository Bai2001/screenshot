<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { load } from "@tauri-apps/plugin-store";
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef } from "vue";

import AppIcon, { type IconName } from "../components/AppIcon.vue";
import UpdateSettingsCard from "../components/UpdateSettingsCard.vue";
import {
  DEFAULT_HOTKEYS,
  HOTKEY_ITEMS,
  eventToShortcut,
  mergeHotkeys,
  normalizeShortcut,
  validateHotkeys,
  type HotkeyField,
  type HotkeySettings,
} from "../lib/hotkeys";
import { api } from "../lib/ipc";
import {
  DEFAULT_THEME,
  THEME_OPTIONS,
  applyTheme,
  normalizeTheme,
  type ThemeMode,
} from "../lib/theme";
import { toast, toastError } from "../lib/toast";
import { formatVersion } from "../lib/updater";

interface TranslateSettings {
  backend: "google" | "openai";
  target: string;
  baseUrl: string;
  apiKey: string;
  model: string;
}

type SettingsTab = "general" | "hotkeys" | "translate";

const NAV_ITEMS: readonly { id: SettingsTab; label: string; icon: IconName }[] = [
  { id: "general", label: "常规", icon: "sliders" },
  { id: "hotkeys", label: "快捷键", icon: "keyboard" },
  { id: "translate", label: "翻译", icon: "translate" },
];

const TARGETS = [
  { value: "zh-CN", label: "简体中文" },
  { value: "en", label: "英语" },
  { value: "ja", label: "日语" },
  { value: "ko", label: "韩语" },
  { value: "fr", label: "法语" },
  { value: "de", label: "德语" },
  { value: "ru", label: "俄语" },
];

const activeTab = ref<SettingsTab>("general");
const activeNav = computed(
  () => NAV_ITEMS.find((item) => item.id === activeTab.value) ?? NAV_ITEMS[0],
);

const hotkeys = reactive<HotkeySettings>({ ...DEFAULT_HOTKEYS });
const translate = reactive<TranslateSettings>({
  backend: "google",
  target: "zh-CN",
  baseUrl: "",
  apiKey: "",
  model: "",
});
const loading = ref(true);
const saving = ref(false);
const recordingField = ref<HotkeyField | null>(null);
const theme = ref<ThemeMode>(DEFAULT_THEME);
const autostart = ref(false);
const autostartBusy = ref(false);
const appVersion = ref("");
let disposed = false;
let unlistenOpenTab: UnlistenFn | null = null;
const themeMedia =
  typeof window !== "undefined" ? window.matchMedia("(prefers-color-scheme: dark)") : null;
const systemDark = ref(themeMedia?.matches ?? false);

const onSystemThemeChange = (event: MediaQueryListEvent): void => {
  systemDark.value = event.matches;
};
// 必须是 shallowRef：Store 实例带私有字段，被 Vue 代理后会抛
// “Cannot read private member from an object whose class did not declare it”。
const store = shallowRef<Awaited<ReturnType<typeof load>> | null>(null);

function switchTab(tab: SettingsTab): void {
  stopRecording();
  activeTab.value = tab;
}

function stopRecording(): void {
  if (recordingField.value !== null) {
    recordingField.value = null;
  }
  window.removeEventListener("keydown", onRecordKeyDown, true);
}

function onRecordKeyDown(event: KeyboardEvent): void {
  const target = recordingField.value;
  if (!target) return;
  if (event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  event.stopPropagation();
  const shortcut = eventToShortcut(event);
  if (!shortcut) return;
  hotkeys[target] = shortcut;
  stopRecording();
}

function startRecording(field: HotkeyField): void {
  if (recordingField.value === field) {
    stopRecording();
    return;
  }
  stopRecording();
  recordingField.value = field;
  window.addEventListener("keydown", onRecordKeyDown, true);
}

function resetHotkeys(): void {
  stopRecording();
  Object.assign(hotkeys, DEFAULT_HOTKEYS);
}

async function selectTheme(mode: ThemeMode): Promise<void> {
  theme.value = mode;
  applyTheme(mode);
  try {
    const saved = await api.setTheme(mode);
    theme.value = saved;
    applyTheme(saved);
    if (store.value) {
      await store.value.set("theme", saved);
    }
  } catch (error) {
    toastError(error, "切换主题失败");
  }
}

async function setAutostartState(next: boolean): Promise<void> {
  if (autostartBusy.value) return;
  const previous = autostart.value;
  autostartBusy.value = true;
  autostart.value = next;
  try {
    const saved = await api.setAutostart(next);
    autostart.value = saved;
    toast(saved ? "已开启开机自启动" : "已关闭开机自启动", "success");
  } catch (error) {
    autostart.value = previous;
    toastError(error, "设置开机自启动失败");
  } finally {
    autostartBusy.value = false;
  }
}

async function reload(): Promise<void> {
  if (!store.value) return;
  const savedTheme = await store.value.get<unknown>("theme");
  theme.value = normalizeTheme(savedTheme);
  applyTheme(theme.value);
  autostart.value = await api.getAutostart().catch(() => false);
  const savedHotkeys = await store.value.get<Partial<HotkeySettings>>("hotkeys");
  Object.assign(hotkeys, mergeHotkeys(savedHotkeys));
  const savedTranslate = await store.value.get<TranslateSettings>("translate");
  if (savedTranslate) {
    translate.backend = savedTranslate.backend === "openai" ? "openai" : "google";
    translate.target = savedTranslate.target || "zh-CN";
    translate.baseUrl = savedTranslate.baseUrl ?? "";
    translate.apiKey = savedTranslate.apiKey ?? "";
    translate.model = savedTranslate.model ?? "";
  }
}

function onSettingsKeyDown(event: KeyboardEvent): void {
  if (recordingField.value || event.isComposing || event.keyCode === 229) return;
  if ((event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey) {
    if (event.key.toLowerCase() === "s" && activeTab.value !== "general") {
      event.preventDefault();
      void saveAll();
    }
  }
}

function onShellContextMenu(event: MouseEvent): void {
  const target = event.target as HTMLElement | null;
  if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) return;
  event.preventDefault();
}

onMounted(async () => {
  themeMedia?.addEventListener("change", onSystemThemeChange);
  window.addEventListener("keydown", onSettingsKeyDown);
  try {
    const unlisten = await listen<string>("open-settings-tab", (event) => {
      if (event.payload === "general" || event.payload === "hotkeys" || event.payload === "translate") {
        switchTab(event.payload);
      }
    });
    if (disposed) {
      unlisten();
    } else {
      unlistenOpenTab = unlisten;
    }
  } catch {
    // 忽略非 Tauri 预览环境事件订阅失败
  }
  try {
    store.value = await load("settings.json", { autoSave: false });
    await reload();
  } catch (error) {
    toastError(error, "读取设置失败");
  } finally {
    loading.value = false;
  }
});

onBeforeUnmount(() => {
  disposed = true;
  unlistenOpenTab?.();
  unlistenOpenTab = null;
  themeMedia?.removeEventListener("change", onSystemThemeChange);
  window.removeEventListener("keydown", onSettingsKeyDown);
  stopRecording();
});

async function saveAll(): Promise<void> {
  if (!store.value || saving.value) return;
  stopRecording();
  const normalized: HotkeySettings = {
    capture: normalizeShortcut(hotkeys.capture),
    copy: normalizeShortcut(hotkeys.copy),
    save: normalizeShortcut(hotkeys.save),
    pin: normalizeShortcut(hotkeys.pin),
    ocrCopy: normalizeShortcut(hotkeys.ocrCopy),
    undo: normalizeShortcut(hotkeys.undo),
    redo: normalizeShortcut(hotkeys.redo),
    cancel: normalizeShortcut(hotkeys.cancel),
  };
  const validationError = validateHotkeys(normalized);
  if (validationError) {
    toast(validationError, "error");
    return;
  }
  saving.value = true;
  try {
    const savedHotkeys = await api.setHotkeys(normalized);
    Object.assign(hotkeys, savedHotkeys);
    await store.value.set("hotkeys", savedHotkeys);
    await store.value.set("translate", {
      backend: translate.backend,
      target: translate.target,
      baseUrl: translate.baseUrl.trim(),
      apiKey: translate.apiKey.trim(),
      model: translate.model.trim(),
    });
    await store.value.save();
    toast("设置已保存并生效", "success");
  } catch (error) {
    toastError(error, "保存设置失败");
    await reload();
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <div class="shell" @contextmenu="onShellContextMenu">
    <aside class="sidebar">
      <nav class="nav" aria-label="设置分类">
        <button
          v-for="item in NAV_ITEMS"
          :key="item.id"
          type="button"
          class="nav-item"
          :class="{ active: activeTab === item.id }"
          @click="switchTab(item.id)"
        >
          <AppIcon :name="item.icon" :size="16" />
          <span>{{ item.label }}</span>
        </button>
      </nav>

      <div class="sidebar-foot">
        <div class="app-title-row">
          <div class="app-name">SnapPin</div>
          <span v-if="appVersion" class="app-version">{{ formatVersion(appVersion) }}</span>
        </div>
        <div class="app-desc">常驻系统托盘 · 关闭不退出</div>
      </div>
    </aside>

    <main class="main">
      <div class="pane-head">
        <h2>{{ activeNav.label }}</h2>
        <button
          v-if="!loading && activeTab === 'hotkeys'"
          type="button"
          class="ghost-btn"
          @click="resetHotkeys"
        >
          恢复默认
        </button>
      </div>

      <div v-if="loading" class="pane-body loading">正在读取配置…</div>

      <template v-else>
        <div class="pane-body">
          <template v-if="activeTab === 'general'">
            <div class="group-card">
              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">主题配色</div>
                  <div class="row-desc">
                    默认跟随系统外观（当前为{{ systemDark ? "深色" : "浅色" }}）
                  </div>
                </div>
                <div class="segmented" role="radiogroup" aria-label="主题配色">
                  <button
                    v-for="item in THEME_OPTIONS"
                    :key="item.value"
                    type="button"
                    class="seg-btn"
                    :class="{ active: theme === item.value }"
                    :aria-pressed="theme === item.value"
                    @click="selectTheme(item.value)"
                  >
                    {{ item.label }}
                  </button>
                </div>
              </div>

              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">开机自启动</div>
                  <div class="row-desc">随 Windows 登录自动启动并静默驻留系统托盘</div>
                </div>
                <button
                  type="button"
                  role="switch"
                  class="switch"
                  :class="{ checked: autostart }"
                  :aria-checked="autostart"
                  aria-label="开机自启动"
                  :disabled="autostartBusy"
                  @click="setAutostartState(!autostart)"
                >
                  <span class="switch-thumb" />
                </button>
              </div>
            </div>

            <UpdateSettingsCard class="extra-gap" @version="appVersion = $event" />
          </template>

          <template v-else-if="activeTab === 'hotkeys'">
            <div class="group-card">
              <div v-for="item in HOTKEY_ITEMS" :key="item.key" class="setting-row compact">
                <div class="row-info inline">
                  <span class="row-title">{{ item.label }}</span>
                  <span class="scope-badge">{{ item.scope }}</span>
                </div>
                <div class="hotkey-controls">
                  <input
                    v-model="hotkeys[item.key]"
                    type="text"
                    class="keycap-input"
                    :placeholder="item.placeholder"
                    spellcheck="false"
                  />
                  <button
                    type="button"
                    class="record-btn"
                    :class="{ active: recordingField === item.key }"
                    @click="startRecording(item.key)"
                  >
                    {{ recordingField === item.key ? "按键…" : "录制" }}
                  </button>
                </div>
              </div>
            </div>
            <p class="footnote">
              支持点击「录制」捕获组合键或手动输入（如 Alt+F1、PrintScreen）；当复制图片设为 Ctrl+C
              且已划选 OCR/翻译文字时仍优先复制文字。
            </p>
          </template>

          <template v-else>
            <div class="group-card">
              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">翻译引擎</div>
                  <div class="row-desc">选择文字识别后的默认翻译服务</div>
                </div>
                <div class="segmented" role="radiogroup" aria-label="翻译引擎">
                  <button
                    type="button"
                    class="seg-btn"
                    :class="{ active: translate.backend === 'google' }"
                    :aria-pressed="translate.backend === 'google'"
                    @click="translate.backend = 'google'"
                  >
                    Google 免费
                  </button>
                  <button
                    type="button"
                    class="seg-btn"
                    :class="{ active: translate.backend === 'openai' }"
                    :aria-pressed="translate.backend === 'openai'"
                    @click="translate.backend = 'openai'"
                  >
                    OpenAI 兼容
                  </button>
                </div>
              </div>

              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">目标语言</div>
                </div>
                <select v-model="translate.target" class="select-ctrl" aria-label="目标语言">
                  <option v-for="item in TARGETS" :key="item.value" :value="item.value">
                    {{ item.label }}
                  </option>
                </select>
              </div>
            </div>

            <div v-if="translate.backend === 'openai'" class="group-card extra-gap">
              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">接口地址</div>
                  <div class="row-desc">填到 /v1 为止，自动追加 /chat/completions</div>
                </div>
                <input
                  v-model="translate.baseUrl"
                  type="text"
                  class="text-ctrl"
                  placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"
                  spellcheck="false"
                />
              </div>

              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">API Key</div>
                </div>
                <input
                  v-model="translate.apiKey"
                  type="password"
                  class="text-ctrl"
                  placeholder="sk-..."
                  spellcheck="false"
                />
              </div>

              <div class="setting-row">
                <div class="row-info">
                  <div class="row-title">模型名称</div>
                </div>
                <input
                  v-model="translate.model"
                  type="text"
                  class="text-ctrl"
                  placeholder="qwen-plus"
                  spellcheck="false"
                />
              </div>
            </div>
          </template>
        </div>

        <footer class="pane-foot">
          <span class="foot-note">
            {{
              activeTab === "general"
                ? "以上选项切换后即时生效"
                : "快捷键与翻译配置需点击「保存并应用」（Ctrl+S）"
            }}
          </span>
          <button
            v-if="activeTab !== 'general'"
            type="button"
            class="primary"
            :disabled="saving"
            @click="saveAll"
          >
            {{ saving ? "保存中…" : "保存并应用" }}
          </button>
        </footer>
      </template>
    </main>
  </div>
</template>

<style scoped>
.shell {
  height: 100vh;
  display: flex;
  overflow: hidden;
  background: var(--bg);
}

.sidebar {
  flex: 0 0 172px;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  padding: 12px 10px;
  background: var(--sidebar-bg);
  border-right: 1px solid var(--line);
}

.nav {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.nav-item {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 10px;
  font-size: 13px;
  text-align: left;
  color: var(--fg);
  background: transparent;
  border-color: transparent;
  border-radius: 7px;
}

.nav-item:hover:not(.active) {
  background: var(--hover-bg);
  border-color: transparent;
}

.nav-item.active {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
}

.sidebar-foot {
  padding: 8px 10px 2px;
  border-top: 1px solid var(--line-subtle);
}

.app-title-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 6px;
}

.app-name {
  font-size: 12px;
  font-weight: 600;
  color: var(--fg);
}

.app-version {
  font-size: 11px;
  color: var(--muted);
}

.app-desc {
  margin-top: 2px;
  font-size: 11px;
  color: var(--muted);
}

.main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}

.pane-head {
  flex-shrink: 0;
  height: 46px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 20px;
  border-bottom: 1px solid var(--line);
}

.pane-head h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
}

.ghost-btn {
  padding: 4px 10px;
  font-size: 12px;
  color: var(--muted);
  background: transparent;
  border-color: var(--line);
}

.pane-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 16px 20px;
}

.pane-body.loading {
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--muted);
  font-size: 13px;
}

.pane-body::-webkit-scrollbar {
  width: 6px;
}

.pane-body::-webkit-scrollbar-thumb {
  background: var(--scrollbar-thumb);
  border-radius: 3px;
}

.pane-body::-webkit-scrollbar-thumb:hover {
  background: var(--scrollbar-thumb-hover);
}

.group-card {
  background: var(--panel);
  border: 1px solid var(--line);
  border-radius: 8px;
  overflow: hidden;
}

.extra-gap {
  margin-top: 14px;
}

.setting-row {
  min-height: 52px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 10px 14px;
}

.setting-row.compact {
  min-height: 42px;
  padding: 7px 14px;
}

.setting-row + .setting-row {
  border-top: 1px solid var(--line-subtle);
}

.row-info {
  min-width: 0;
  flex: 1;
}

.row-info.inline {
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

.row-desc {
  margin-top: 2px;
  font-size: 11.5px;
  color: var(--muted);
}

.scope-badge {
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 10.5px;
  color: var(--muted);
  background: var(--hover-bg);
  white-space: nowrap;
}

.segmented {
  display: inline-flex;
  align-items: center;
  padding: 2px;
  gap: 2px;
  background: var(--panel-2);
  border: 1px solid var(--line);
  border-radius: 7px;
  flex-shrink: 0;
}

.seg-btn {
  padding: 4px 10px;
  font-size: 12px;
  color: var(--muted);
  background: transparent;
  border-color: transparent;
  border-radius: 5px;
}

.seg-btn:hover:not(.active) {
  color: var(--fg);
  background: var(--hover-bg);
  border-color: transparent;
}

.seg-btn.active {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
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

.hotkey-controls {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.keycap-input {
  width: 146px;
  padding: 4px 8px;
  text-align: center;
  font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  font-size: 12px;
  background: var(--panel-2);
}

.record-btn {
  width: 56px;
  padding: 4px 0;
  font-size: 12px;
}

.record-btn.active {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
}

.select-ctrl {
  width: 180px;
  flex-shrink: 0;
}

.text-ctrl {
  width: 240px;
  flex-shrink: 0;
}

.footnote {
  margin: 10px 2px 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--muted);
}

.pane-foot {
  flex-shrink: 0;
  height: 48px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 0 20px;
  background: var(--panel);
  border-top: 1px solid var(--line);
}

.foot-note {
  font-size: 12px;
  color: var(--muted);
}

.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
  padding: 5px 16px;
  font-size: 12.5px;
}
</style>
