import { defineStore } from 'pinia'

// Sort entries within a group: original(s) first, then copies ordered by
// filename (exact groups) or modified date (similar/sameDate groups).
// Called once when groups are stored so filteredGroups never re-sorts.
function sortedGroupEntries(g) {
  const copies = g.entries.filter(e => !e.isOriginal).sort((a, b) => {
    if (g.kind === 'exact') {
      return fileName(a.path).localeCompare(fileName(b.path), undefined, { sensitivity: 'base' })
    }
    return a.modified < b.modified ? -1 : a.modified > b.modified ? 1 : 0
  })
  return [...g.entries.filter(e => e.isOriginal), ...copies]
}

function normalizeGroups(groups) {
  return groups.map(g => ({ ...g, entries: sortedGroupEntries(g) }))
}
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { load } from '@tauri-apps/plugin-store'
import { logger } from '../utils/logger'
import { errorMessage } from '../utils/errors'
import { fileName, fileExt } from '../utils/formatters'
import { isPartialScan, needsExactMatchRescan, useDuplicatesHistoryStore } from './duplicatesHistory'
import { useMetadataStore } from './metadata'
import { useSettings } from '../composables/useSettings'
import { useThumbnailStore } from './thumbnails'
import { usePanelStore } from './panel'

const reviewStore = () => load('duplicate-reviews.json', { autoSave: false })

function reviewKey(group) {
  // Group order and the copy marked original can change between scans.
  const files = group.entries.map(({ path, sizeBytes, modified }) => [path, sizeBytes, modified])
  files.sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0)
  return JSON.stringify(files)
}

export const useDuplicatesStore = defineStore('duplicates', {
  state: () => ({
    folders: [],
    scanning: false,
    stopping: false,
    scanLabel: '',
    progress: { scanned: 0, total: 0 },
    analyzeProgress: { analyzed: 0, total: 0, phase: '' },
    scanStartTime: null,
    _etaSamples: [],
    groups: [],
    reviewedGroupKeys: new Set(),
    showReviewed: false,
    savingReview: false,
    reviewError: null,
    reviewsLoaded: false,
    failedFiles: [],
    filter: 'all',
    extFilter: '',
    dupSortBy: 'group',
    dupSortDir: 'desc',
    searchQuery: '',
    similarityThreshold: 90,
    multiSelect: false,
    selected: new Set(),
    scanDone: false,
    error: null,
    networkFolders: new Set(),
    lightbox: null,
    // ID of the history entry currently displayed in the results panel.
    // Set after each completed scan; used by Sidebar to highlight the active entry.
    activeHistoryEntryId: null,
    fingerprinting: false,
    // Retention rule: which copy to treat as the original in each group.
    // Serialises as { kind: 'highestResolution' | 'oldestDate' | 'newestDate' |
    //                 'highestSharpness' | 'filenamePattern', pattern?: string }
    retentionRule: { kind: 'highestResolution' },
  }),

  getters: {
    // Each stage is a separate computed so Vue caches it independently.
    // Changing only searchQuery skips the kind/ext stages; changing only
    // dupSortBy skips all filter stages, etc.

    // Stage 1 — filter by group kind
    _groupsByKind(state) {
      const isSameDateSimilar = g => g.kind === 'sameDate' && g.similarity != null
      const isSameDateOnly    = g => g.kind === 'sameDate' && g.similarity == null
      if (state.filter === 'all')      return state.groups
      if (state.filter === 'exact')    return state.groups.filter(g => g.kind === 'exact')
      if (state.filter === 'similar')  return state.groups.filter(g => g.kind === 'similar' || isSameDateSimilar(g))
      if (state.filter === 'sameDate') return state.groups.filter(g => isSameDateOnly(g))
      return state.groups.filter(g => g.kind === state.filter)
    },

    // Stage 2 — filter by file extension
    _groupsByExt(state) {
      if (!state.extFilter) return this._groupsByKind
      const ext = state.extFilter.toLowerCase()
      return this._groupsByKind.filter(g =>
        g.entries.some(e => fileExt(e.path) === ext)
      )
    },

    // Stage 3 — filter by search query
    _groupsBySearch(state) {
      const q = state.searchQuery.trim().toLowerCase()
      if (!q) return this._groupsByExt
      return this._groupsByExt.filter(g =>
        g.entries.some(e => fileName(e.path).toLowerCase().includes(q))
      )
    },

    // Stage 4 — sort
    _groupsSorted(state) {
      const isSameDateSimilar = g => g.kind === 'sameDate' && g.similarity != null
      const sortKey = g => {
        if (g.kind === 'exact')   return 0
        if (g.kind === 'similar') return 1
        if (isSameDateSimilar(g)) return 2
        return 3
      }
      const arr = [...this._groupsBySearch]
      if (state.dupSortBy === 'group') {
        // desc: exact → similar → sameDate-similar → sameDate
        // asc:  sameDate → sameDate-similar → similar → exact
        const dir = state.dupSortDir === 'asc' ? -1 : 1
        arr.sort((a, b) => {
          const ka = sortKey(a)
          const kb = sortKey(b)
          if (ka !== kb) return (ka - kb) * dir
          if ((ka === 1 || ka === 2) && a.similarity != null && b.similarity != null) {
            return (b.similarity ?? 0) - (a.similarity ?? 0)
          }
          return 0
        })
      } else {
        // Date or title: pure sort, kind order is ignored
        const dir = state.dupSortDir === 'desc' ? -1 : 1
        arr.sort((a, b) => {
          if (state.dupSortBy === 'title') {
            const aName = fileName(a.entries[0]?.path).toLowerCase()
            const bName = fileName(b.entries[0]?.path).toLowerCase()
            return aName < bName ? -dir : aName > bName ? dir : 0
          }
          // date: dateTaken, fall back to modified
          const aDate = a.entries[0]?.dateTaken || a.entries[0]?.modified || ''
          const bDate = b.entries[0]?.dateTaken || b.entries[0]?.modified || ''
          return aDate < bDate ? -dir : aDate > bDate ? dir : 0
        })
      }
      return arr
    },

    reviewedGroups(state) {
      if (!state.reviewedGroupKeys.size) return new Set()
      return new Set(state.groups.filter(group => state.reviewedGroupKeys.has(reviewKey(group))))
    },

    // Stage 5 — hide reviewed groups after applying the other filters.
    filteredGroups(state) {
      if (state.showReviewed || !this.reviewedGroups.size) return this._groupsSorted
      return this._groupsSorted.filter(group => !this.reviewedGroups.has(group))
    },

    groupCounts(state) {
      const isSameDateSimilar = g => g.kind === 'sameDate' && g.similarity != null
      const isSameDateOnly    = g => g.kind === 'sameDate' && g.similarity == null

      const counts = {
        all:      state.groups.length,
        exact:    0,
        similar:  0,
        sameDate: 0,
      }
      for (const g of state.groups) {
        if (g.kind === 'exact')        counts.exact++
        else if (g.kind === 'similar') counts.similar++
        else if (isSameDateSimilar(g)) counts.similar++  // counted under similar filter
        else if (isSameDateOnly(g))    counts.sameDate++
      }
      return counts
    },

    // Sorted list of unique file extensions present across all current groups.
    availableExtensions(state) {
      const exts = new Set()
      for (const g of state.groups) {
        for (const e of g.entries) {
          const ext = fileExt(e.path)
          if (ext) exts.add(ext)
        }
      }
      return [...exts].sort()
    },

    selectedCount(state) {
      return state.selected.size
    },
    progressPercent(state) {
      if (!state.progress.total) return 0
      return Math.round((state.progress.scanned / state.progress.total) * 100)
    },
    // ETA using a 10-second rolling window to handle variable processing speed
    etaSeconds(state) {
      const samples = state._etaSamples
      if (samples.length < 2) return null
      const newest = samples[samples.length - 1]
      const oldest = samples[0]
      const windowSecs = (newest.time - oldest.time) / 1000
      if (windowSecs < 1) return null
      const processedInWindow = newest.scanned - oldest.scanned
      if (processedInWindow <= 0) return null
      const rate = processedInWindow / windowSecs  // images/sec in window
      const remaining = state.progress.total - state.progress.scanned
      if (remaining <= 0) return null
      const eta = Math.round(remaining / rate)
      // Only show ETA if it's meaningful (more than 2s and less than 1h)
      if (eta < 2 || eta > 3600) return null
      return eta
    },
  },

  actions: {
    addFolder(path) {
      if (!this.folders.includes(path)) this.folders.push(path)
    },
    removeFolder(path) {
      this.folders = this.folders.filter(f => f !== path)
    },

    async loadReviews() {
      try {
        const store = await reviewStore()
        this.reviewedGroupKeys = new Set(await store.get('groups') ?? [])
        if (!this.showReviewed) this.setShowReviewed(false)
        this.reviewsLoaded = true
        this.reviewError = null
      } catch (e) {
        this.reviewError = 'Could not load reviewed groups.'
        logger.warn('Could not load reviewed groups:', errorMessage(e))
      }
    },

    async setGroupReviewed(group, reviewed) {
      if (this.savingReview) return
      this.savingReview = true
      this.reviewError = null
      try {
        if (!this.reviewsLoaded) await this.loadReviews()
        if (!this.reviewsLoaded) return

        const key = reviewKey(group)
        if (this.reviewedGroupKeys.has(key) === reviewed) return
        const keys = new Set(this.reviewedGroupKeys)
        if (reviewed) keys.add(key)
        else keys.delete(key)

        const store = await reviewStore()
        await store.set('groups', [...keys])
        await store.save()
        this.reviewedGroupKeys = keys
        if (reviewed && this.reviewedGroups.has(group)) this.deselectGroup(group)
        if (!this.reviewedGroups.size) this.showReviewed = false
      } catch (e) {
        this.reviewError = 'Could not save the review. Please try again.'
        logger.warn('Could not save reviewed groups:', errorMessage(e))
      } finally {
        this.savingReview = false
      }
    },

    setShowReviewed(show) {
      this.showReviewed = show
      if (!show && this.selected.size) {
        for (const group of this.reviewedGroups) this.deselectGroup(group)
      }
    },

    deselectGroup(group) {
      for (const entry of group.entries) this.selected.delete(entry.path)
    },

    toggleSelected(path) {
      if (this.selected.has(path)) this.selected.delete(path)
      else this.selected.add(path)
    },
    selectCopies() {
      this.selected = new Set(
        this.groups
          .filter(group => !this.reviewedGroups.has(group))
          .flatMap(g => g.entries)
          .filter(e => !e.isOriginal)
          .map(e => e.path)
      )
    },

    async applyRetentionRule(rule) {
      if (!this.groups.length) return
      this.retentionRule = rule
      try {
        this.groups = normalizeGroups(await invoke('apply_retention_rule_cmd', { groups: this.groups, rule }))
      } catch (e) {
        logger.warn('apply_retention_rule_cmd failed:', errorMessage(e))
      }
    },
    clearSelection() {
      this.selected = new Set()
    },

    resetScanResults() {
      this.activeHistoryEntryId = null
      this.scanDone = false
      this.groups = []
      this.showReviewed = false
      this.failedFiles = []
      this.filter = 'all'
      this.extFilter = ''
      this.dupSortBy = 'group'
      this.dupSortDir = 'desc'
      this.selected = new Set()
      this.multiSelect = false
      this.searchQuery = ''
      this.lightbox = null
      const panel = usePanelStore()
      if (!panel.activePanel?.dirty && !panel.activePanel?.saving) panel.closePanel()
      this.error = null
    },

    async showScanResults(entry) {
      this.groups = entry.groups
      this.failedFiles = entry.failedFiles ?? []
      this.activeHistoryEntryId = entry.id
      this.scanDone = true
      // Classify only the roots, after publishing the saved groups. A slow or
      // disconnected drive must not hold up the history view.
      const folders = entry.folders
      try {
        const checks = await Promise.all(folders.map(path => invoke('is_network_path', { path })))
        if (this.activeHistoryEntryId !== entry.id) return
        const networkFolders = folders.filter((_, i) => checks[i])
        this.setNetworkFolders(networkFolders)
        useThumbnailStore().setNetworkFolders(networkFolders)
      } catch { /* ignore */ }
    },

    loadFromHistory(entry) {
      if (this.scanning) return
      this.folders = [...entry.folders]
      this.similarityThreshold = entry.threshold ?? 90
      if (isPartialScan(entry)) return this.startScan(entry)
      if (this.scanDone && this.activeHistoryEntryId === entry.id) return

      this.resetScanResults()
      if (needsExactMatchRescan(entry)) {
        this.error = 'This saved scan used an older rule for exact duplicates.'
        return
      }
      if (!Array.isArray(entry.groups) || (entry.groups.length === 0 && entry.duplicates > 0)) {
        this.error = 'No group results were saved for this scan.'
        return
      }
      this.showScanResults(entry)
    },

    async startScan(resumeEntry = null) {
      if (this.scanning) return
      const folders = [...this.folders]
      const threshold = this.similarityThreshold
      const settings = useSettings()
      const fastMode = resumeEntry ? resumeEntry.fastMode ?? false : settings.fastMode.value
      const crossDatePhash = resumeEntry ? resumeEntry.crossDatePhash ?? true : settings.crossDatePhash.value
      if (resumeEntry?.retentionRule) this.retentionRule = resumeEntry.retentionRule
      const options = { folders, threshold, fastMode, crossDatePhash, retentionRule: this.retentionRule }
      const history = useDuplicatesHistoryStore()
      this.scanning = true
      this.resetScanResults()
      useThumbnailStore().clearCache()
      this.progress = resumeEntry?.partialProgress ?? { scanned: 0, total: 0 }
      this.scanLabel = resumeEntry ? 'Resuming scan…' : ''
      this.analyzeProgress = { analyzed: 0, total: 0, phase: '' }
      this.scanStartTime = Date.now()
      this._etaSamples = []
      logger.info(`scan started — ${folders.length} folder(s): ${folders.join(', ')}`)

      let unlisten, unlistenAnalyze
      let lastScanned = -1
      try {
        unlisten = await listen('scan_progress', (event) => {
          // Parallel workers can deliver events out of order. The first event
          // replaces the saved count with this run's validated cache hits.
          if (event.payload.scanned <= lastScanned) return
          lastScanned = event.payload.scanned
          this.progress = event.payload
          if (!this.stopping) this.scanLabel = ''
          const now = Date.now()
          this._etaSamples.push({ scanned: event.payload.scanned, time: now })
          const cutoff = now - 10000
          this._etaSamples = this._etaSamples.filter(s => s.time >= cutoff)
        })
        unlistenAnalyze = await listen('analyze_progress', (event) => {
          this.analyzeProgress = event.payload
        })
        const hammingThreshold = Math.round((100 - threshold) / 100 * 64)

        logger.info('computing directory fingerprint...')
        let fingerprint = null
        let entry = null
        try {
          if (!this.stopping) {
            this.fingerprinting = !resumeEntry
            fingerprint = await invoke('directory_fingerprint', { paths: folders, prepareScan: true })
            if (!resumeEntry && !this.stopping) entry = history.getCached(folders, fingerprint, threshold, fastMode, crossDatePhash)
          }
        } catch {
          if (!this.stopping) logger.warn('fingerprint failed, proceeding with full scan')
        } finally {
          this.fingerprinting = false
        }

        if (entry) {
          await history.saveCompleted(entry)
        } else {
          const result = this.stopping
            ? { partialProgress: this.progress }
            : await invoke('scan_directories', {
              paths: folders, hammingThreshold, crossDatePhash, fastMode,
              retentionRule: options.retentionRule, prepared: fingerprint != null,
            })
          let partialProgress = result.partialProgress
          const previous = resumeEntry?.partialProgress
          // Stopping while validating the same library leaves its cached rows intact.
          if (previous && partialProgress && lastScanned < 0 && fingerprint === resumeEntry.fingerprint &&
              previous.total === partialProgress.total && previous.scanned > partialProgress.scanned) {
            partialProgress = previous
          }
          const previousDuration = Math.max(0, resumeEntry?.durationMs ?? 0)
          entry = await history.addEntry(options, {
            groups: normalizeGroups(result.groups ?? []),
            failedFiles: result.failedFiles,
            partialProgress,
            fingerprint: fingerprint ?? (this.stopping ? resumeEntry?.fingerprint : null),
            durationMs: previousDuration + Date.now() - this.scanStartTime,
          }, resumeEntry?.id)
          if (isPartialScan(entry)) {
            this.activeHistoryEntryId = entry.id
            return
          }
        }
        this.showScanResults(entry)
      } catch (e) {
        logger.error('scan failed:', errorMessage(e))
        this.error = errorMessage(e)
      } finally {
        this.scanning = false
        this.stopping = false
        this.fingerprinting = false
        this.scanLabel = ''
        this.scanStartTime = null
        unlisten?.()
        unlistenAnalyze?.()
      }
    },

    async stopScan() {
      if (!this.scanning || this.stopping) return
      logger.warn('scan stopped by user')
      this.stopping = true
      this.scanLabel = 'Stopping…'
      await invoke('stop_scan')
      // Do NOT set scanning = false here — the startScan finally block handles it.
      // This prevents starting a new scan while Rust is still winding down.
    },

    openLightbox(entries, index) {
      this.lightbox = { entries, index }
    },
    closeLightbox() {
      this.lightbox = null
    },

    // Patch the matching entry inside groups[] after a metadata save
    updateGroupEntry(path, metadata) {
      const d      = new Date()
      const pad    = n => String(n).padStart(2, '0')
      const now    = `${d.getFullYear()}-${pad(d.getMonth()+1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
      const device = [metadata.make, metadata.model].filter(Boolean).join(' ') || null
      for (const group of this.groups) {
        const idx = group.entries.findIndex(e => e.path === path)
        if (idx !== -1) {
          group.entries.splice(idx, 1, {
            ...group.entries[idx],
            modified:     now,
            dateTaken:    metadata.dateTimeOriginal ?? group.entries[idx].dateTaken,
            gpsLatitude:  metadata.gpsLatitude  ?? null,
            gpsLongitude: metadata.gpsLongitude ?? null,
            device,
          })
          group.entries = sortedGroupEntries(group)
          break
        }
      }
    },
    async saveMetadata(update) {
      const active = usePanelStore().activePanel
      if (!active) return
      active.saving = true
      active.error = null
      try {
        const path = active.entry.path
        await invoke('write_metadata', { path, update })
        const metadata = await invoke('read_metadata', { path })
        active.metadata = metadata
        active.dirty = false
        useMetadataStore().updateEntryFromMetadata(path, metadata)
        this.updateGroupEntry(path, metadata)
      } catch (e) {
        active.error = errorMessage(e)
      } finally {
        active.saving = false
      }
      return active.error
    },
    async saveBatchMetadata(update) {
      const active = usePanelStore().activePanel
      if (!active?.batch) return
      active.saving = true
      active.error = null
      try {
        const paths = active.entries.map(e => e.path)
        // Single backend call writes every file in one exiftool process —
        // avoids the concurrent-write storm that failed intermittently on NAS.
        const failed = new Set(await invoke('batch_write_metadata', { paths, update }))
        const written = paths.filter(path => !failed.has(path))
        const reads = await Promise.allSettled(written.map(path => invoke('read_metadata', { path })))
        const metaStore = useMetadataStore()
        const allMetadata = []
        reads.forEach((read, i) => {
          if (read.status === 'rejected') {
            active.error ??= errorMessage(read.reason)
            return
          }
          const path = written[i]
          metaStore.updateEntryFromMetadata(path, read.value)
          this.updateGroupEntry(path, read.value)
          allMetadata.push(read.value)
        })
        if (failed.size) {
          active.error = `Could not update ${failed.size} of ${paths.length} files.`
        }
        if (!active.error) {
          active.allMetadata = allMetadata
          active.dirty = false
        }
      } catch (e) {
        active.error = errorMessage(e)
      } finally {
        active.saving = false
      }
      return active.error
    },
    lightboxNext() {
      if (!this.lightbox) return
      this.lightbox.index = (this.lightbox.index + 1) % this.lightbox.entries.length
    },
    lightboxPrev() {
      if (!this.lightbox) return
      this.lightbox.index = (this.lightbox.index - 1 + this.lightbox.entries.length) % this.lightbox.entries.length
    },
    setNetworkFolders(folders) {
      this.networkFolders = new Set(folders)
    },

    isNetworkPath(path) {
      for (const f of this.networkFolders) {
        if (path.startsWith(f)) return true
      }
      return false
    },

    async deleteSelected() {
      const paths = [...this.selected]
      const pathSet = new Set(paths)
      logger.info(`deleting ${paths.length} files`)
      try {
        await invoke('delete_files', { paths })
        logger.info('delete_files returned ok')
      } catch (e) {
        logger.error(`delete_files failed: ${errorMessage(e)}`)
        throw e
      }

      const updated = this.groups
        .map(g => {
          const remaining = g.entries.filter(e => !pathSet.has(e.path))
          if (remaining.length < 2) return null
          const hasOriginal = remaining.some(e => e.isOriginal)
          if (!hasOriginal) {
            // Fix: use size_bytes (snake_case) as it comes from Rust serialization
            const best = [...remaining].sort((a, b) =>
              (b.size_bytes - a.size_bytes) || (b.width * b.height - a.width * a.height)
            )[0]
            remaining.forEach(e => { e.isOriginal = e.path === best.path })
          }
          return { ...g, entries: sortedGroupEntries({ ...g, entries: remaining }) }
        })
        .filter(Boolean)

      this.groups = updated
      this.selected = new Set()
      useThumbnailStore().removeThumbnails(paths)
      logger.info(`groups after delete: ${this.groups.length}`)

      const history = useDuplicatesHistoryStore()
      const histEntry = history.entries.find(e => e.id === this.activeHistoryEntryId)
      if (histEntry) {
        histEntry.fingerprint = null
        histEntry.groups = this.groups
        histEntry.duplicates = this.groups.length
        histEntry.imageCount = this.groups.reduce((count, group) => count + group.entries.length, 0)
        await history._save()
      }
    },
  },
})
