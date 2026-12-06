<template>
  <div>
    <span v-for="(line, index) in lines" :key="index" :class="`notes-${line.type}`">{{ line.text }}</span>
    <span v-if="!lines.length" class="notes-text">Changes for this version are unavailable.</span>
  </div>
</template>

<script setup>
import { computed } from 'vue'
import { parseReleaseNotes } from '../utils/formatters'

const props = defineProps({ notes: String })
const lines = computed(() => parseReleaseNotes(props.notes))
</script>
