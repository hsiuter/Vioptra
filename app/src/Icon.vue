<script setup lang="ts">
// Eight teeth around the middle.
const gear = Array.from({ length: 32 }, (_, i) => {
  const r = i % 4 < 2 ? 10 : 7.4, a = ((i + (i % 2 ? -0.15 : 0.15)) * Math.PI) / 16;
  return `${i ? "L" : "M"}${(12 + r * Math.cos(a)).toFixed(2)} ${(12 + r * Math.sin(a)).toFixed(2)}`;
}).join("") + "ZM15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0";
const paths = {
  gear,
  pause: "M8.5 5v14M15.5 5v14",
  play: "M8 5l11 7-11 7z",
  rotate: "M19.5 12a7.5 7.5 0 1 1-2.4-5.5M17.5 2.5v4.3h-4.3",
  mirror: "M12 3v18M8.5 7v10H3zM15.5 7v10H21z",
  fill: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5M9.5 9h5v6h-5z",
  light: "M13 2.5L5 14h6l-1 7.5L19 10h-6.5z",
};
defineProps<{ name: keyof typeof paths }>();
</script>

<template><svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path :d="paths[name]" /></svg></template>
