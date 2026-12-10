import { createHistoryStore, foldersKey } from './historyFactory'

const GROUPING_VERSION = 2

// Cache key includes threshold, fastMode and crossDatePhash so that each combination
// produces a separate history entry (different options may return different groups).
function cacheKey(folders, threshold, fastMode, crossDatePhash) {
  return `${foldersKey(folders)}@@${threshold}@@${fastMode ? 'fast' : 'precise'}@@${crossDatePhash ? 'cross' : 'nocross'}`
}

function entryCacheKey(e) {
  return cacheKey(e.folders, e.threshold ?? 90, e.fastMode ?? false, e.crossDatePhash ?? true)
}

export function isPartialScan(entry) {
  return entry.partialProgress != null || entry.durationMs === -1
}

export function needsExactMatchRescan(entry) {
  // Old snapshots have no content hashes to distinguish exact from visual matches.
  return entry.groupingVersion !== GROUPING_VERSION && Array.isArray(entry.groups) && entry.groups.some(group =>
    group.kind === 'exact' || group.similarity === 100 || entry.threshold === 100
  )
}

function hasSavedResults(entry) {
  return !isPartialScan(entry) && Array.isArray(entry.groups) &&
    (entry.duplicates == null || entry.groups.length === entry.duplicates)
}

export const useDuplicatesHistoryStore = createHistoryStore({
  id: 'duplicatesHistory',
  historyKey: 'scanHistory',
  logPrefix: 'history',
  clearLabel: 'scan history',

  // Older versions could leave a checkpoint alongside a later finished scan.
  // A checkpoint created after the result is still resumable.
  restoreEntries(entries) {
    const finished = entries.filter(hasSavedResults)
    return entries.filter(entry => !isPartialScan(entry) || !finished.some(result =>
      entryCacheKey(result) === entryCacheKey(entry) && Date.parse(result.date) > Date.parse(entry.date)
    ))
  },

  async addEntry(options, { groups = [], failedFiles = [], partialProgress, fingerprint, durationMs }, resumeId) {
    const key = entryCacheKey(options)
    const sameScan = e => entryCacheKey(e) === key
    const existing = this.entries.find(e => e.id === resumeId)
      ?? this.entries.find(e => sameScan(e) && isPartialScan(e))
      ?? (!partialProgress ? this.entries.find(sameScan) : null)

    const entry = {
      ...options,
      groupingVersion: GROUPING_VERSION,
      id: existing?.id ?? Date.now(),
      date: existing?.date ?? new Date().toISOString(),
      durationMs: existing?.durationMs > 0 && !isPartialScan(existing) ? existing.durationMs : durationMs,
      partialProgress,
      duplicates: groups.length,
      imageCount: groups.reduce((count, group) => count + group.entries.length, 0),
      fingerprint: fingerprint ?? null,
      groups,
      failedFiles,
    }

    if (partialProgress) {
      this._upsert(e => e.id === entry.id, entry)
      await this._save()
    } else {
      await this.saveCompleted(entry)
    }
    return entry
  },

  extraActions: {
    async saveCompleted(entry) {
      const key = entryCacheKey(entry)
      const superseded = this.entries.filter(e => e.id !== entry.id && entryCacheKey(e) === key)
      if (!superseded.length && this.entries.includes(entry)) return
      for (const old of superseded) {
        delete this.folderStatus[old.id]
        delete this.missingFolders[old.id]
      }
      this.entries = this.entries.filter(e => !superseded.includes(e))
      this._upsert(e => e.id === entry.id, entry)
      await this._save()
    },

    // A new scan can reuse a complete result, including one with zero matches.
    getCached(folders, fingerprint, threshold, fastMode, crossDatePhash) {
      const key = cacheKey(folders, threshold, fastMode, crossDatePhash)
      if (!fingerprint) return null
      return this.entries.find(e => entryCacheKey(e) === key && e.fingerprint === fingerprint &&
        hasSavedResults(e) && !needsExactMatchRescan(e) && !e.failedFiles?.length) ?? null
    },
  },
})
