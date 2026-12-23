<template>
  <CollapsibleSection :collapsible="collapsible" :collapsed="collapsed" @toggle="emit('toggle')">
    <template #title>Details</template>

    <div class="ps-edit-rows">
      <div v-for="field in fields" :key="field.key" class="ps-edit-row">
        <label class="ps-label" :for="id + field.key">{{ field.label }}</label>
        <div class="detail-input">
          <input
            :id="id + field.key"
            class="ps-input"
            type="text"
            :value="props[field.key]"
            :placeholder="isMixed(field) ? 'Various values' : field.placeholder"
            @input="update(field.key, $event.target.value)"
          />
          <RemoveFieldButton
            v-if="props[field.key] || isMixed(field)"
            :title="'Remove ' + field.key"
            @click="update(field.key, '')"
          />
        </div>
      </div>
    </div>

    <p class="ps-save-notice" v-if="showNotice">
      Changes are written directly to the file's EXIF data.
    </p>
  </CollapsibleSection>
</template>

<script setup>
import { useId } from 'vue'
import RemoveFieldButton from './RemoveFieldButton.vue'
import CollapsibleSection from './CollapsibleSection.vue'
import '../styles/panel-sections.css'

const props = defineProps({
  description:    String,
  artist:         String,
  copyright:      String,
  descMixed:      { type: Boolean, default: false },
  artistMixed:    { type: Boolean, default: false },
  copyrightMixed: { type: Boolean, default: false },
  showNotice:     { type: Boolean, default: false },
  collapsible:    { type: Boolean, default: false },
  collapsed:      { type: Boolean, default: true },
})
const emit = defineEmits(['toggle', 'update:description', 'update:artist', 'update:copyright', 'change'])

const id = useId()
const fields = [
  { key: 'description', label: 'Description', mixed: 'descMixed', placeholder: 'Add a description…' },
  { key: 'artist', label: 'Artist', mixed: 'artistMixed', placeholder: 'Photographer name…' },
  { key: 'copyright', label: 'Copyright', mixed: 'copyrightMixed', placeholder: '© Year Name…' },
]

function isMixed(field) {
  return props[field.mixed] && props[field.key] == null
}

function update(key, value) {
  emit('update:' + key, value)
  emit('change')
}
</script>

<style scoped>
.detail-input {
  display: flex;
  align-items: center;
  gap: 4px;
}

.detail-input .ps-input {
  flex: 1;
  min-width: 0;
}
</style>
