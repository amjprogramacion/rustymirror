<template>
  <button type="button" class="ps-field-btn ps-field-btn--remove" :title="title" :aria-label="title">
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
      <line x1="18" y1="6" x2="6" y2="18"/>
      <line x1="6" y1="6" x2="18" y2="18"/>
    </svg>
  </button>
</template>

<script setup>
defineProps({ title: { type: String, required: true } })
</script>
