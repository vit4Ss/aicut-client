<script setup lang="ts">
import RiIcon from './RiIcon.vue'
defineProps<{ label: string; value: string | number; icon: string; foot?: string; trend?: string; up?: boolean }>()
</script>

<template>
  <div class="art-card stat-card">
    <span class="stat-label">{{ label }}</span>
    <span class="stat-num">{{ value }}</span>
    <span class="stat-foot">
      <slot name="foot">{{ foot }}</slot>
      <b v-if="trend" :class="up ? 'text-success' : 'text-danger'">{{ trend }}</b>
    </span>
    <span class="stat-icon"><RiIcon :name="icon" /></span>
  </div>
</template>
