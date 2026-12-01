import { reactive } from "vue";

export type ToastKind = "info" | "success" | "error";

export interface ToastItem {
  id: number;
  text: string;
  kind: ToastKind;
}

const state = reactive<{ items: ToastItem[] }>({ items: [] });
let seq = 0;

export const toastState = state;

export function toast(text: string, kind: ToastKind = "info", duration = 2600): void {
  const id = ++seq;
  state.items.push({ id, text, kind });
  setTimeout(() => {
    const index = state.items.findIndex((item) => item.id === id);
    if (index >= 0) state.items.splice(index, 1);
  }, duration);
}

export function toastError(error: unknown, fallback = "操作失败"): void {
  const text =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : String(error ?? "");
  toast(text && text !== "undefined" ? text : fallback, "error", 4600);
}
