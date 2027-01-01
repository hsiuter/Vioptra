<script setup lang="ts">
import { computed } from "vue";

const props = defineProps<{ label: string; text: string; value: number; min: number; max: number; step?: number }>();
const emit = defineEmits<{ move: [value: number] }>();
const filled = computed(() => `${Math.min(100, Math.max(0, ((props.value - props.min) / (props.max - props.min || 1)) * 100))}%`);
</script>

<template>
  <label class="slider">
    <template v-if="text"><span>{{ label }}</span><output>{{ text }}</output></template>
    <input type="range" :min="min" :max="max" :step="step ?? 1" :value="value" :aria-label="label" :aria-valuetext="text || undefined" :style="{ '--filled': filled }"
      @input="emit('move', Number(($event.target as HTMLInputElement).value))" />
  </label>
</template>
