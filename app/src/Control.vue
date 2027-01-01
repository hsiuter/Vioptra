<script setup lang="ts">
// One thing the camera can choose by itself: what it uses now, who decides, and room for sliders.
defineProps<{ label: string; text: string; mode: string; modes: { key: string; label: string; off?: boolean }[] }>();
const emit = defineEmits<{ mode: [key: string] }>();
</script>

<template>
  <section class="control">
    <div class="head">
      <h2>{{ label }}</h2><output>{{ text }}</output>
      <div class="seg" role="group" :aria-label="label">
        <button v-for="m in modes" :key="m.key" :aria-pressed="mode === m.key" :disabled="m.off" @click="emit('mode', m.key)">{{ m.label }}</button>
      </div>
    </div>
    <slot />
  </section>
</template>
