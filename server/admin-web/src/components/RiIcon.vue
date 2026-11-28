<script setup lang="ts">
import { icons } from '@/icons'
defineProps<{ name: string }>()
</script>

<template>
  <svg class="ri" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path :d="icons[name]" /></svg>
</template>
