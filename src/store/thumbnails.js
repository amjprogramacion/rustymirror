import { defineStore } from 'pinia'
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { useSettings } from '../composables/useSettings'
import { fileExt } from '../utils/formatters'

const MAX_QUEUE = 10_000

export const useThumbnailStore = defineStore('thumbnails', {
  state: () => ({
    thumbCache: {},
    directSrcCache: {},
    _thumbQueue: [],
    _thumbActive: 0,
    _pending: new Map(),
    heicThumbGenerated: 0,
    networkFolders: new Set(),
  }),
  actions: {
    clearCache() {
      this.thumbCache = {}
      this.directSrcCache = {}
      this._thumbQueue = []
      this._pending.clear()
      this.heicThumbGenerated = 0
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
    setThumb(path, src)     { this.thumbCache[path] = src },
    setDirectSrc(path, src) { this.directSrcCache[path] = src },
    // Drop in-memory thumbnails for deleted files so they can't be shown again.
    removeThumbnails(paths) {
      for (const p of paths) {
        this.dequeueThumbnail(p)
        this._pending.delete(p)
        delete this.thumbCache[p]
        delete this.directSrcCache[p]
      }
    },
    clearThumbQueue()       { this._thumbQueue = [] },
    dequeueThumbnail(path) {
      const idx = this._thumbQueue.indexOf(path)
      if (idx !== -1) this._thumbQueue.splice(idx, 1)
    },
    enqueueThumbnail(path) {
      if (path in this.thumbCache) return
      if (this.directSrcCache[path]) return
      if (this._pending.has(path) || this._thumbQueue.includes(path)) return
      if (this._thumbQueue.length >= MAX_QUEUE) return
      this._thumbQueue.push(path)
      this._flushThumbQueue()
    },
    _flushThumbQueue() {
      const MAX = useSettings().thumbConcurrency.value
      while (this._thumbActive < MAX && this._thumbQueue.length > 0) {
        const path = this._thumbQueue.shift()
        if (path in this.thumbCache) continue
        if (this.directSrcCache[path]) continue
        this._thumbActive++
        const request = invoke('get_thumbnail', { path })
        this._pending.set(path, request)
        request.then(src => {
            if (this._pending.get(path) !== request) return
            this.thumbCache[path] = src
            this.heicThumbGenerated++
          })
          .catch(() => {
            if (this._pending.get(path) !== request) return
            const ext = fileExt(path)
            const rustOnly = ext === 'heic' || ext === 'heif' || ext === 'png'
            if (!rustOnly && !this.isNetworkPath(path)) {
              this.directSrcCache[path] = convertFileSrc(path)
            } else {
              this.thumbCache[path] = '__error__'
            }
          })
          .finally(() => {
            if (this._pending.get(path) === request) this._pending.delete(path)
            this._thumbActive--
            this._flushThumbQueue()
          })
      }
    },
  },
})
