<template>
  <dialog ref="dialog" class="save-progress" aria-label="Save metadata" @cancel.prevent="askToStop(progress)">
    <template v-if="progress.prompt && !progress.inFlight">
      <strong>Stop saving metadata?</strong>
      <p>Keep the saved changes or restore the original files?</p>
      <p>{{ progress.saved }} of {{ progress.selectionSize }} saved.</p>
      <div class="choices">
        <button class="btn" @click="progress.choose('keep')">Stop and keep changes</button>
        <button class="btn btn-danger" @click="progress.choose('revert')">Stop and revert changes</button>
        <button class="btn" @click="progress.choose(null)">Continue saving</button>
      </div>
    </template>
    <div v-else-if="progress.finishing || progress.decision === 'revert'" class="save-phase" role="status">
      {{ progress.decision === 'revert' ? 'Restoring originals…' : 'Finishing save…' }}
    </div>
    <div v-else role="status">
      <div class="save-heading">
        <span class="save-phase">{{ progress.refreshing ? 'Refreshing metadata…' : 'Writing metadata…' }}</span>
        <strong>{{ percent }}%</strong>
      </div>
      <div class="save-track" role="progressbar" aria-label="Saving metadata" :aria-valuenow="percent">
        <div class="save-fill" :style="{ width: percent + '%' }" />
      </div>
      <div class="save-count">
        Step {{ progress.refreshing ? 2 : 1 }} of 2
        <span v-if="progress.total > 1">{{ progress.processed }} / {{ progress.total }} files</span>
      </div>
      <button
        v-if="!progress.decision"
        class="btn cancel"
        :disabled="!!progress.prompt"
        :aria-label="progress.prompt ? 'Waiting for current files to finish' : 'Cancel'"
        @click="askToStop(progress)"
      >
        <span v-if="progress.prompt" class="cancel-spinner" aria-hidden="true" />
        <template v-else>Cancel</template>
      </button>
    </div>
  </dialog>
</template>

<script setup>
import { computed, onMounted, ref } from 'vue'
import { askToStop } from '../utils/metadataSave'

const props = defineProps({ progress: { type: Object, required: true } })
const dialog = ref(null)
onMounted(() => dialog.value.showModal())
// Count completed operations, not elapsed time. Each file is written then re-read.
const percent = computed(() => {
  const { refreshing, processed, total } = props.progress
  return (refreshing ? 50 : 0) + Math.floor(50 * processed / Math.max(1, total))
})
</script>

<style scoped>
.save-progress {
  margin: auto;
  box-sizing: content-box;
  padding: 16px 22px;
  border: 1px solid var(--border-color);
  border-radius: var(--border-radius-lg);
  background: var(--bg-secondary);
  color: var(--text-primary);
  box-shadow: 0 8px 32px rgba(0,0,0,0.5);
  font-size: var(--font-size-sm);
  width: min(280px, 70vw);
  font-variant-numeric: tabular-nums;
  cursor: default;
}
.save-progress::backdrop { background: rgba(0,0,0,0.25); }
.save-progress p { margin-top: 8px; line-height: 1.5; color: var(--text-secondary); }
.choices { display: grid; gap: 8px; margin-top: 16px; }
.cancel { margin: 14px auto 0; min-width: 90px; }
.btn:not(.btn-danger) { color: inherit; background: transparent; border: 1px solid var(--border-color); }
.btn:not(.btn-danger):hover { background: var(--bg-hover); }
.btn:focus-visible { outline: 2px solid var(--color-accent); outline-offset: 2px; }
.save-heading, .save-count {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
}
.save-phase {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.save-phase::before, .cancel-spinner {
  content: '';
  box-sizing: border-box;
  width: 16px;
  height: 16px;
  flex-shrink: 0;
  border: 2px solid rgba(255,255,255,0.15);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: spin 0.7s linear infinite;
}
@keyframes spin { to { transform: rotate(360deg); } }
.save-heading strong { color: var(--color-accent); }
.save-track {
  height: 6px;
  margin: 10px 0 7px;
  border-radius: 6px;
  overflow: hidden;
  background: var(--border-color);
}
.save-fill {
  height: 100%;
  background: var(--color-accent);
  transition: width 120ms linear;
}
.save-count {
  color: var(--text-secondary);
  font-size: var(--font-size-xs);
}
</style>
