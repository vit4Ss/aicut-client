<script setup lang="ts">
import RiIcon from './RiIcon.vue'
defineProps<{ text: string; icon?: string }>()
</script>

<template>
  <div class="empty-state"><RiIcon :name="icon || 'stack'" /><span>{{ text }}</span></div>
</template>
