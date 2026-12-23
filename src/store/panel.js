import { defineStore } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import { errorMessage } from '../utils/errors'
import { useMetadataStore } from './metadata'

export const usePanelStore = defineStore('panel', {
  state: () => ({
    // null when closed.
    // Single: { entry, metadata, loading, saving, error, dirty }
    // Batch:  { batch: true, entries, allMetadata, loading, saving, error, dirty }
    activePanel: null,
    saveProgress: null,
    panelHeight: 300,
  }),
  actions: {
    openPanel(entry) {
      this.activePanel = { entry, metadata: null, loading: true, saving: false, error: null, dirty: false }
      Promise.resolve().then(() => this._fetchMetadata(entry.path))
    },
    async _fetchMetadata(path) {
      try {
        const metadata = await invoke('read_metadata', { path })
        if (this.activePanel && !this.activePanel.batch && this.activePanel.entry?.path === path) {
          this.activePanel = { ...this.activePanel, metadata, loading: false }
        }
        const device = [metadata.make, metadata.model].filter(Boolean).join(' ')
        if (device) useMetadataStore().saveDiscoveredDevice(device)
      } catch (e) {
        if (this.activePanel && !this.activePanel.batch && this.activePanel.entry?.path === path) {
          this.activePanel = { ...this.activePanel, loading: false, error: errorMessage(e) }
        }
      }
    },
    openBatchPanel(entries) {
      this.activePanel = { batch: true, entries, allMetadata: null, loading: true, saving: false, error: null, dirty: false }
      const batch = this.activePanel
      Promise.resolve().then(() => this._fetchBatchMetadata(batch))
    },
    async _fetchBatchMetadata(batch) {
      try {
        const allMetadata = await Promise.all(batch.entries.map(e => invoke('read_metadata', { path: e.path })))
        batch.allMetadata = allMetadata
        const metaStore = useMetadataStore()
        for (const metadata of allMetadata) {
          const device = [metadata.make, metadata.model].filter(Boolean).join(' ')
          if (device) metaStore.saveDiscoveredDevice(device)
        }
      } catch (e) {
        batch.error = errorMessage(e)
      } finally {
        batch.loading = false
      }
    },
    closePanel() {
      this.activePanel = null
    },
  },
})
