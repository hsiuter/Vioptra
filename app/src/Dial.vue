<script setup lang="ts">
import { computed } from "vue";
import { t } from "./text";

// One camera control: automatic with the phone's own value shown, or a slider.
const props = defineProps<{
  label: string; text: string; manual: boolean; index: number; max: number; step?: number; min?: number;
  disabled?: boolean; modes?: { key: string; label: string }[]; mode?: string;
}>();
const emit = defineEmits<{ mode: [key: string]; move: [index: number] }>();
const modes = computed(() => props.modes ?? [{ key: "auto", label: t.value.auto }, { key: "manual", label: t.value.manual }]);
</script>

<template>
  <div class="dial" :class="{ manual, disabled }">
    <div class="head">
      <span class="label">{{ label }}</span>
      <output>{{ text }}</output>
      <div class="seg" role="group" :aria-label="label">
        <button v-for="m in modes" :key="m.key" :aria-pressed="(mode ?? (manual ? 'manual' : 'auto')) === m.key"
          :disabled="disabled" @click="emit('mode', m.key)">{{ m.label }}</button>
      </div>
    </div>
    <input type="range" :min="min ?? 0" :max="max" :step="step ?? 1" :value="index" :disabled="disabled || !manual"
      :aria-label="label" :aria-valuetext="text" @input="emit('move', Number(($event.target as HTMLInputElement).value))" />
  </div>
</template>
