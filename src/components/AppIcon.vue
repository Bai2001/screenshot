<script setup lang="ts">
export type IconName =
  | "rect"
  | "ellipse"
  | "arrow"
  | "pen"
  | "text"
  | "mosaic"
  | "undo"
  | "redo"
  | "ocr"
  | "translate"
  | "eye"
  | "eye-off"
  | "copy-text"
  | "pin"
  | "save"
  | "copy"
  | "close"
  | "spinner"
  | "sliders"
  | "keyboard";

withDefaults(
  defineProps<{
    name: IconName;
    size?: number;
  }>(),
  {
    size: 16,
  },
);
</script>

<template>
  <svg
    class="app-icon"
    :class="{ spin: name === 'spinner' }"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.9"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <rect v-if="name === 'rect'" x="4" y="5" width="16" height="14" rx="2" />
    <ellipse v-else-if="name === 'ellipse'" cx="12" cy="12" rx="8.5" ry="6.5" />
    <path v-else-if="name === 'arrow'" d="M5 19 19 5M11 5h8v8" />
    <path v-else-if="name === 'pen'" d="M12 20h8M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z" />
    <path v-else-if="name === 'text'" d="M5 6V4h14v2M12 4v16M9 20h6" />
    <g v-else-if="name === 'mosaic'" fill="currentColor" stroke="none">
      <rect x="4" y="4" width="4.5" height="4.5" rx="0.8" />
      <rect x="15.5" y="4" width="4.5" height="4.5" rx="0.8" />
      <rect x="9.75" y="9.75" width="4.5" height="4.5" rx="0.8" />
      <rect x="4" y="15.5" width="4.5" height="4.5" rx="0.8" />
      <rect x="15.5" y="15.5" width="4.5" height="4.5" rx="0.8" />
      <rect x="9.75" y="4" width="4.5" height="4.5" rx="0.8" opacity="0.35" />
      <rect x="4" y="9.75" width="4.5" height="4.5" rx="0.8" opacity="0.35" />
      <rect x="15.5" y="9.75" width="4.5" height="4.5" rx="0.8" opacity="0.35" />
      <rect x="9.75" y="15.5" width="4.5" height="4.5" rx="0.8" opacity="0.35" />
    </g>
    <path v-else-if="name === 'undo'" d="M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 0 11H11" />
    <path v-else-if="name === 'redo'" d="m15 14 5-5-5-5M20 9H9.5a5.5 5.5 0 0 0 0 11H13" />
    <path
      v-else-if="name === 'ocr'"
      d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M4 16v2a2 2 0 0 0 2 2h2M16 20h2a2 2 0 0 0 2-2v-2M8 9h8M8 12h6M8 15h4"
    />
    <path
      v-else-if="name === 'translate'"
      d="m5 8 6 6M4 14l6-6 2-3M2 5h12M7 2h1M22 22l-5-10-5 10M14 18h6"
    />
    <g v-else-if="name === 'eye'">
      <path d="M2 12s3.5-6 10-6 10 6 10 6-3.5 6-10 6-10-6-10-6Z" />
      <circle cx="12" cy="12" r="2.5" />
    </g>
    <path
      v-else-if="name === 'eye-off'"
      d="M9.88 9.88a3 3 0 1 0 4.24 4.24M10.73 5.08A10.4 10.4 0 0 1 12 5c6.5 0 10 7 10 7a13.2 13.2 0 0 1-1.67 2.68M6.61 6.61A13.5 13.5 0 0 0 2 12s3.5 7 10 7a9.7 9.7 0 0 0 5.39-1.61M2 2l20 20"
    />
    <g v-else-if="name === 'copy-text'">
      <rect x="8" y="8" width="12" height="13" rx="2" />
      <path d="M4 16V5a2 2 0 0 1 2-2h9M11.5 12h5M11.5 15.5h3.5" />
    </g>
    <path
      v-else-if="name === 'pin'"
      d="M12 17v5M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 1 1 0 0 0 1-1V4a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v1a1 1 0 0 0 1 1 1 1 0 0 1 1 1Z"
    />
    <path
      v-else-if="name === 'save'"
      d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2ZM17 21v-8H7v8M7 3v5h8"
    />
    <g v-else-if="name === 'copy'">
      <rect x="9" y="9" width="11" height="11" rx="2" />
      <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
    </g>
    <path v-else-if="name === 'close'" d="M18 6 6 18M6 6l12 12" />
    <path v-else-if="name === 'spinner'" d="M12 3a9 9 0 1 1-9 9" />
    <g v-else-if="name === 'sliders'">
      <path d="M4 7h4M12 7h8M4 17h8M16 17h4" />
      <circle cx="10" cy="7" r="2" />
      <circle cx="14" cy="17" r="2" />
    </g>
    <g v-else-if="name === 'keyboard'">
      <rect x="2.5" y="5" width="19" height="14" rx="2.5" />
      <path
        d="M6.5 9.5h.01M10 9.5h.01M13.5 9.5h.01M17 9.5h.01M6.5 13h.01M10 13h.01M13.5 13h.01M17 13h.01M8 16h8"
      />
    </g>
  </svg>
</template>

<style scoped>
.app-icon {
  display: block;
  flex-shrink: 0;
}

.spin {
  animation: app-icon-spin 0.8s linear infinite;
}

@keyframes app-icon-spin {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}
</style>
