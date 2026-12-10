<template>
  <Transition name="mbp-slide">
    <div
      v-if="panel.activePanel"
      class="mbp-panel"
      :style="{ height: panelHeight + 'px' }"
      @keydown.escape="panel.closePanel()"
    >
      <!-- Resize handle (top edge) -->
      <div class="mbp-resize-handle" @mousedown.prevent="startResize" />

      <!-- Header row -->
      <div class="mbp-header">
        <!-- Single mode: thumbnail + file info -->
        <div class="mbp-left" v-if="!isBatch">
          <div class="mbp-thumb-wrap">
            <video
              v-if="isVideo(entry.path) && !videoError"
              :src="videoSrc"
              class="mbp-thumb mbp-video"
              preload="metadata"
              muted
              @error="videoError = true"
            />
            <img
              v-else-if="thumbSrc"
              :src="thumbSrc"
              class="mbp-thumb"
              draggable="false"
            />
            <div v-else class="mbp-thumb-placeholder">
              <span class="mbp-thumb-ext">{{ fileExt(entry.path).toUpperCase() }}</span>
            </div>
          </div>
          <div class="mbp-file-info">
            <p class="mbp-filename" :title="entry.path">{{ fileName(entry.path) }}</p>
            <p class="mbp-filepath" :title="entry.path">Editing {{ selectionLabel }}<template v-if="folderPath(entry.path)"> · {{ folderPath(entry.path) }}</template></p>
          </div>
        </div>
        <!-- Batch mode: icon + count -->
        <div class="mbp-left" v-else>
          <div class="mbp-batch-icon">✦</div>
          <div class="mbp-file-info">
            <p class="mbp-filename">Editing {{ selectionLabel }}</p>
            <p class="mbp-filepath">Batch EXIF edit</p>
          </div>
        </div>

        <button class="mbp-close" @click="panel.closePanel()" title="Close">✕</button>
      </div>

      <!-- Loading state -->
      <div v-show="panel.activePanel?.loading" class="mbp-loading">
        <span class="mbp-spinner" />
        <span>Reading metadata…</span>
      </div>

      <!-- Error state -->
      <div v-show="panel.activePanel?.error && !panel.activePanel?.loading" class="mbp-error">
        {{ panel.activePanel?.error }}
      </div>

      <!-- ── Unified sections (single + batch) ── -->
      <div v-if="!panel.activePanel?.loading && !panel.activePanel?.error && (meta || (isBatch && batchAgg))" class="mbp-sections-wrap">
        <div class="mbp-sections">

          <!-- File & Camera -->
          <PanelSectionFileCamera
            class="mbp-section"
            :meta="meta"
            :batchAgg="batchAgg"
            :is-batch="isBatch"
            :edit-device="isBatch ? batchEdit.device : edit.device"
            @update:device="v => { isBatch ? (batchEdit.device = v) : (edit.device = v); if (panel.activePanel) panel.activePanel.dirty = true }"
          />

          <!-- Date taken -->
          <PanelSectionDate
            class="mbp-section"
            :value="isBatch ? batchEdit.dateTimeOriginal : edit.dateTimeOriginal"
            :is-mixed="isBatch && batchAgg?.dateTimeOriginal === MIXED"
            :show-hint="isBatch && batchAgg?.dateTimeOriginal === MIXED && !batchEdit.dateTimeOriginal"
            @change="v => { isBatch ? (batchEdit.dateTimeOriginal = v) : (edit.dateTimeOriginal = v); if (panel.activePanel) panel.activePanel.dirty = true }"
          />

          <!-- Location -->
          <div class="mbp-section mbp-section--location">
            <div class="mbp-location-left">
              <div class="mbp-location-header">
                <div class="mbp-section-title">Location</div>
                <div class="mbp-loc-actions">
                  <button
                    v-if="canCopyLocation"
                    class="mbp-loc-btn"
                    @click="copyLocation"
                    title="Copy location (lat, lon)"
                  ><CopyIcon /></button>
                  <button
                    v-if="metaStore.copiedLocation"
                    class="mbp-loc-btn"
                    @click="pasteLocation"
                    title="Paste copied location"
                  ><PasteIcon /></button>
                  <button
                    v-if="showDeleteLocation"
                    class="mbp-loc-btn mbp-loc-btn--danger"
                    @click="onDeleteLocation"
                    title="Delete location"
                  ><DeleteIcon /></button>
                </div>
              </div>

              <!-- Single mode: geocoded name + combined/split inputs -->
              <template v-if="!isBatch">
                <div class="mbp-rows" v-if="hasGpsPreview">
                  <div class="mbp-row" v-if="locationLoading">
                    <span class="mbp-label">Location</span>
                    <span class="mbp-value mbp-value--muted">Fetching…</span>
                  </div>
                  <div class="mbp-row" v-else-if="locationName">
                    <span class="mbp-label">Location</span>
                    <span class="mbp-value">{{ locationName }}</span>
                  </div>
                </div>
                <div v-if="showCombinedInput" class="mbp-edit-rows">
                  <label class="mbp-edit-row">
                    <input class="mbp-input" type="text" v-model="gpsCombinedRaw" @input="onCombinedInput" :class="{ 'mbp-input--error': gpsCombinedError }" placeholder="39°48'43.1&quot;N 0°25'29.1&quot;W" />
                  </label>
                  <p v-if="gpsCombinedError" class="mbp-gps-error">{{ gpsCombinedError }}</p>
                </div>
                <div v-else class="mbp-gps-col">
                  <label class="mbp-edit-row">
                    <span class="mbp-label">Latitude</span>
                    <input class="mbp-input" type="text" v-model="gpsLatitudeRaw" @input="onGpsInput('lat')" @blur="normalizeGpsInput('lat')" :class="{ 'mbp-input--error': gpsLatError }" placeholder="40.71600" />
                  </label>
                  <label class="mbp-edit-row">
                    <span class="mbp-label">Longitude</span>
                    <input class="mbp-input" type="text" v-model="gpsLongitudeRaw" @input="onGpsInput('lon')" @blur="normalizeGpsInput('lon')" :class="{ 'mbp-input--error': gpsLonError }" placeholder="-74.00600" />
                  </label>
                  <p v-if="gpsLatError || gpsLonError" class="mbp-gps-error">{{ gpsLatError || gpsLonError }}</p>
                </div>
              </template>

              <!-- Batch mode: always combined input -->
              <template v-else>
                <div class="mbp-edit-rows">
                  <label class="mbp-edit-row">
                    <input class="mbp-input" type="text" v-model="batchGpsCombinedRaw" @input="onBatchGpsInput" :class="{ 'mbp-input--error': batchGpsCombinedError }" :placeholder="batchAgg.gps.mixed ? 'Various values' : '39°48\'43.1&quot;N 0°25\'29.1&quot;W'" />
                  </label>
                  <p v-if="batchGpsCombinedError" class="mbp-gps-error">{{ batchGpsCombinedError }}</p>
                  <p v-if="batchAgg.gps.mixed && !batchGpsCombinedRaw" class="mbp-various-hint">Various values — leave empty to keep each file's location</p>
                </div>
              </template>

              <!-- Custom locations -->
              <div v-if="canCopyLocation || metaStore.savedLocations.length" class="mbp-custom-loc">
                <div class="select-field">
                  <select
                    class="sort-select filter-select"
                    :value="matchedCustomLocation"
                    @change="onCustomLocationSelect"
                  >
                    <option value="" disabled hidden>Custom location…</option>
                    <option value="__save__">Save as custom location</option>
                    <template v-if="metaStore.savedLocations.length">
                      <option value="__sep__" disabled>──────────────</option>
                      <option v-for="loc in metaStore.savedLocations" :key="loc.name" :value="loc.name">
                        {{ loc.name }}
                      </option>
                    </template>
                  </select>
                  <SelectChevron />
                </div>
              </div>
            </div>

            <!-- Map -->
            <div class="mbp-location-map">
              <MapPreview
                ref="mapPreviewRef"
                :lat="isBatch ? batchPreviewLat : singleMapCenter.lat"
                :lon="isBatch ? batchPreviewLon : singleMapCenter.lon"
                :scroll-wheel-zoom="true"
                :show-marker="isBatch ? (!batchGpsDelete && ((!batchAgg.gps.mixed && batchAgg.gps.lat != null) || batchGpsParsed != null)) : hasGpsPreview"
                :reset-key="mapResetKey"
                :saved-view="savedMapView"
                @set-location="onMapSetLocation"
              />
            </div>
          </div>

          <!-- Exposure -->
          <PanelSectionExposure
            v-if="!isBatch ? hasExposureInfo : hasExposureInfoBatch"
            class="mbp-section"
            :meta="meta"
            :batchAgg="batchAgg"
            :is-batch="isBatch"
          />

          <!-- Details -->
          <PanelSectionDetails
            class="mbp-section mbp-section--details"
            :description="isBatch ? batchEdit.imageDescription : edit.imageDescription"
            :artist="isBatch ? batchEdit.artist : edit.artist"
            :copyright="isBatch ? batchEdit.copyright : edit.copyright"
            :desc-mixed="isBatch && batchAgg?.imageDescription === MIXED"
            :artist-mixed="isBatch && batchAgg?.artist === MIXED"
            :copyright-mixed="isBatch && batchAgg?.copyright === MIXED"
            :show-notice="!isBatch && !panel.activePanel?.dirty && !panel.activePanel?.saving"
            @update:description="v => { isBatch ? (batchEdit.imageDescription = v) : (edit.imageDescription = v) }"
            @update:artist="v => { isBatch ? (batchEdit.artist = v) : (edit.artist = v) }"
            @update:copyright="v => { isBatch ? (batchEdit.copyright = v) : (edit.copyright = v) }"
            @change="panel.activePanel && (panel.activePanel.dirty = true)"
          />

        </div>

        <!-- Floating action bar -->
        <Transition name="mbp-bar">
          <div class="mbp-float-bar" v-if="panel.activePanel?.dirty || panel.activePanel?.saving">
            <div class="mbp-actions">
              <button class="mbp-btn mbp-btn-ghost" @click="isBatch ? resetBatch() : resetEdit()" :disabled="panel.activePanel?.saving">Reset</button>
              <button class="mbp-btn mbp-btn-primary" @click="isBatch ? saveBatch() : save()" :disabled="panel.activePanel?.saving">
                <span v-if="panel.activePanel?.saving">Saving…</span>
                <span v-else>Save to {{ selectionLabel }}</span>
              </button>
            </div>
          </div>
        </Transition>

        <SaveLocationModal :show="showSaveModal" :lat="saveModalLat" :lon="saveModalLon" :existing="metaStore.savedLocations" @save="onSaveCustomLocation" @close="showSaveModal = false" />

      </div>

      <!-- Save notification (centered) -->
      <Teleport to="body">
        <Transition name="mbp-notify">
          <div v-if="notification" class="mbp-notify-overlay" @click="notification.type !== 'saving' && (notification = null)">
            <div class="mbp-notify-card" :class="`mbp-notify--${notification.type}`" @click.stop>
              <span v-if="notification.type === 'saving'" class="mbp-notify-spinner" />
              <span v-else class="mbp-notify-icon">{{ notification.type === 'success' ? '✓' : '✕' }}</span>
              <span class="mbp-notify-msg">{{ notification.message }}</span>
            </div>
          </div>
        </Transition>
      </Teleport>

    </div>
  </Transition>
</template>

<script setup>
import { ref, computed, watch, onBeforeUnmount } from 'vue'
import { convertFileSrc } from '@tauri-apps/api/core'
import { useDuplicatesStore } from '../store/duplicates'
import { usePanelStore } from '../store/panel'
import { useThumbnailStore } from '../store/thumbnails'
import { useMapViewStore } from '../store/mapView'
import { useMetadataStore } from '../store/metadata'
import MapPreview from './MapPreview.vue'
import CopyIcon from './CopyIcon.vue'
import PasteIcon from './PasteIcon.vue'
import DeleteIcon from './DeleteIcon.vue'
import SaveLocationModal from './SaveLocationModal.vue'
import SelectChevron from './SelectChevron.vue'
import '../styles/sidebar-shared.css'
import { fileExt, fileName, folderPath, isVideo } from '../utils/formatters'
import { useGpsEditor, parseCombinedGps } from '../composables/useGpsEditor'
import PanelSectionFileCamera from './PanelSectionFileCamera.vue'
import PanelSectionExposure   from './PanelSectionExposure.vue'
import PanelSectionDate       from './PanelSectionDate.vue'
import PanelSectionDetails    from './PanelSectionDetails.vue'
import { MIXED_VALUE as MIXED } from '../constants'

function splitDevice(device) {
  if (!device) return { make: '', model: '' }
  const idx = device.indexOf(' ')
  if (idx === -1) return { make: device, model: '' }
  return { make: device.slice(0, idx), model: device.slice(idx + 1) }
}

const store     = useDuplicatesStore()
const panel     = usePanelStore()
const thumbs    = useThumbnailStore()
const metaStore = useMetadataStore()
const HEIC      = new Set(['heic', 'heif'])

// ── Panel height resize ───────────────────────────────────────────────────────
const MIN_HEIGHT = 200
const panelHeight = computed({
  get: () => panel.panelHeight,
  set: v => { panel.panelHeight = v }
})

function startResize(e) {
  const startY = e.clientY
  const startH = panelHeight.value

  function onMove(e) {
    const delta = startY - e.clientY
    panelHeight.value = Math.max(MIN_HEIGHT, startH + delta)
  }
  function onUp() {
    window.removeEventListener('mousemove', onMove)
    window.removeEventListener('mouseup', onUp)
  }
  window.addEventListener('mousemove', onMove)
  window.addEventListener('mouseup', onUp)
}

const mapViewStore  = useMapViewStore()
const mapPreviewRef = ref(null)

onBeforeUnmount(() => {
  panelHeight.value = 300
  const state = mapPreviewRef.value?.getMapState()
  if (state) mapViewStore.metadata = state
})

// ── Store accessors ───────────────────────────────────────────────────────────
const activePanel = computed(() => panel.activePanel)
const entry = computed(() => activePanel.value?.entry ?? {})
const meta  = computed(() => activePanel.value?.metadata ?? null)

const notification = ref(null)
let   notifyTimer  = null

function showNotification(type, message, duration = 2500) {
  clearTimeout(notifyTimer)
  notification.value = { type, message }
  if (duration > 0) {
    notifyTimer = setTimeout(() => { notification.value = null }, duration)
  }
}

// ── Batch / single mode ───────────────────────────────────────────────────────
const isBatch = computed(() => panel.activePanel?.batch === true)
const selectionLabel = computed(() => {
  const selection = activePanel.value
  if (!selection) return ''
  const entries = selection.batch ? selection.entries : [selection.entry]
  const count = entries.length
  if (!count) return '0 files'

  const firstIsVideo = isVideo(entries[0].path)
  if (entries.some(entry => isVideo(entry.path) !== firstIsVideo)) return `${count} files`

  const type = firstIsVideo ? 'video' : 'image'
  return `${count} ${type}${count === 1 ? '' : 's'}`
})

// ── Batch: GPS helpers ────────────────────────────────────────────────────────
function decimalToDms(decimal, type) {
  const sign = decimal < 0
  const abs  = Math.abs(decimal)
  const deg  = Math.floor(abs)
  const mf   = (abs - deg) * 60
  const min  = Math.floor(mf)
  const sec  = ((mf - min) * 60).toFixed(1)
  const dir  = type === 'lat' ? (sign ? 'S' : 'N') : (sign ? 'W' : 'E')
  return `${deg}°${min}'${sec}"${dir}`
}
function formatBatchGps(lat, lon) {
  return `${decimalToDms(lat, 'lat')} ${decimalToDms(lon, 'lon')}`
}

// ── Batch: aggregated values ──────────────────────────────────────────────────
const batchAgg = computed(() => {
  if (!isBatch.value || !panel.activePanel?.allMetadata) return null
  const all     = panel.activePanel.allMetadata
  const entries = panel.activePanel.entries

  function agg(fn) {
    const vals  = all.map(fn)
    const first = vals[0]
    return vals.every(v => v === first) ? (first ?? null) : MIXED
  }

  // GPS: compare geocoded location names from the metadata store
  const names    = entries.map(e => metaStore.locationNames[e.path] ?? null)
  const lats     = all.map(m => m.gpsLatitude)
  const hasAny   = lats.some(l => l != null)
  const allHave  = hasAny && lats.every(l => l != null)
  let gps
  if (!hasAny) {
    gps = { mixed: false, lat: null, lon: null }
  } else if (!allHave) {
    gps = { mixed: true, lat: null, lon: null }
  } else {
    const baseLat = all[0].gpsLatitude
    const baseLon = all[0].gpsLongitude
    const coordsSame = all.every(m => m.gpsLatitude === baseLat && m.gpsLongitude === baseLon)
    gps = coordsSame
      ? { mixed: false, lat: baseLat, lon: baseLon }
      : { mixed: true,  lat: null, lon: null }
  }

  return {
    // File & Camera
    fileSize:     agg(m => m.fileSize  ?? null),
    width:        agg(m => m.width     || null),
    height:       agg(m => m.height    || null),
    make:         agg(m => m.make      ?? null),
    model:        agg(m => m.model     ?? null),
    lensModel:    agg(m => m.lensModel ?? null),
    software:     agg(m => m.software  ?? null),
    // Exposure
    exposureTime: agg(m => m.exposureTime ?? null),
    fNumber:      agg(m => m.fNumber      ?? null),
    isoSpeed:     agg(m => m.isoSpeed     ?? null),
    focalLength:  agg(m => m.focalLength  ?? null),
    flash:        agg(m => m.flash        ?? null),
    whiteBalance: agg(m => m.whiteBalance ?? null),
    exposureMode: agg(m => m.exposureMode ?? null),
    meteringMode: agg(m => m.meteringMode ?? null),
    // Editable
    dateTimeOriginal: agg(m => m.dateTimeOriginal ?? null),
    imageDescription: agg(m => m.imageDescription ?? null),
    artist:           agg(m => m.artist           ?? null),
    copyright:        agg(m => m.copyright        ?? null),
    gps,
  }
})

// ── Batch: edit state ─────────────────────────────────────────────────────────
const batchEdit = ref({ dateTimeOriginal: null, imageDescription: null, artist: null, copyright: null, device: null })
const batchGpsCombinedRaw   = ref('')
const batchGpsCombinedError = ref(null)
const batchGpsDelete        = ref(false) // staged "delete location" for the whole selection

function resetBatch() {
  const agg = batchAgg.value
  if (!agg || !panel.activePanel) return
  const deviceMixed = agg.make === MIXED || agg.model === MIXED
  batchEdit.value = {
    dateTimeOriginal: agg.dateTimeOriginal === MIXED ? null : agg.dateTimeOriginal,
    imageDescription: agg.imageDescription === MIXED ? null : agg.imageDescription,
    artist:           agg.artist           === MIXED ? null : agg.artist,
    copyright:        agg.copyright        === MIXED ? null : agg.copyright,
    device:           deviceMixed ? null : [agg.make, agg.model].filter(Boolean).join(' '),
  }
  batchGpsCombinedRaw.value   = (!agg.gps.mixed && agg.gps.lat != null) ? formatBatchGps(agg.gps.lat, agg.gps.lon) : ''
  batchGpsCombinedError.value = null
  batchGpsDelete.value        = false
  if (panel.activePanel) panel.activePanel.dirty = false
}

watch(batchAgg, (agg) => { if (agg) resetBatch() }, { immediate: true })

function onBatchGpsInput() {
  batchGpsCombinedError.value = null
  batchGpsDelete.value = false
  if (panel.activePanel) panel.activePanel.dirty = true
}

const batchGpsParsed    = computed(() => parseCombinedGps(batchGpsCombinedRaw.value))

const SPAIN_CENTER = { lat: 40.416775, lon: -3.703790 }

// Single mode: use GPS coords if available, Spain otherwise
const singleMapCenter = computed(() => ({
  lat: previewLat.value ?? SPAIN_CENTER.lat,
  lon: previewLon.value ?? SPAIN_CENTER.lon,
}))

// Always show the map in batch mode: use typed coords → first image with GPS → Spain as fallback
const batchMapCenter = computed(() => {
  if (batchGpsParsed.value) return batchGpsParsed.value
  const first = panel.activePanel?.allMetadata?.find(m => m.gpsLatitude != null)
  return first ? { lat: first.gpsLatitude, lon: first.gpsLongitude } : SPAIN_CENTER
})

const batchPreviewLat    = computed(() => batchMapCenter.value.lat)
const batchPreviewLon    = computed(() => batchMapCenter.value.lon)
const batchHasGpsPreview = computed(() => isBatch.value)

// resetKey: increments when the map should fully reset (new image in single, panel open/close)
const mapResetKey  = ref(0)
const savedMapView = ref(mapViewStore.metadata)

// Save map state the moment the panel closes (before v-if removes MapPreview from DOM)
watch(() => panel.activePanel, (p, prev) => {
  if (prev && !p) {
    const state = mapPreviewRef.value?.getMapState()
    if (state) mapViewStore.metadata = state // keep for tool-switch restore
    savedMapView.value = null                        // reset for same-tool reopen
  }
}, { flush: 'sync' })

watch(meta, (m, prev) => { if (!isBatch.value && m !== prev) mapResetKey.value++ })

async function saveBatch() {
  batchGpsCombinedError.value = null

  let lat = null, lon = null
  if (batchGpsCombinedRaw.value.trim()) {
    const parsed = parseCombinedGps(batchGpsCombinedRaw.value)
    if (!parsed) { batchGpsCombinedError.value = 'Invalid coordinates'; return }
    lat = parsed.lat
    lon = parsed.lon
  }

  // null device = mixed/unchanged; '' = delete; non-empty string = set new device
  let devMake = null, devModel = null, devDelete = false
  if (batchEdit.value.device !== null) {
    const origDevice = (() => {
      const agg = batchAgg.value
      if (!agg || agg.make === MIXED || agg.model === MIXED) return null
      return [agg.make, agg.model].filter(Boolean).join(' ')
    })()
    if (batchEdit.value.device !== origDevice) {
      if (batchEdit.value.device === '') {
        devDelete = true
      } else {
        const split = splitDevice(batchEdit.value.device)
        devMake  = split.make  || null
        devModel = split.model || null
      }
    }
  }
  const savedSelectionLabel = selectionLabel.value
  showNotification('saving', 'Saving changes…', 0)
  await store.saveBatchMetadata({
    dateTimeOriginal: batchEdit.value.dateTimeOriginal || null,
    imageDescription: batchEdit.value.imageDescription || null,
    artist:           batchEdit.value.artist           || null,
    copyright:        batchEdit.value.copyright        || null,
    gpsLatitude:      lat,
    gpsLongitude:     lon,
    deleteGps:        batchGpsDelete.value,
    make:         devMake,
    model:        devModel,
    deleteDevice: devDelete,
  })
  if (panel.activePanel?.error) {
    showNotification('error', panel.activePanel.error, 4000)
  } else {
    showNotification('success', `Saved to ${savedSelectionLabel}`)
  }
}

// ── GPS editor ────────────────────────────────────────────────────────────────
const {
  gpsLatitudeRaw, gpsLongitudeRaw,
  gpsLatError, gpsLonError,
  gpsCombinedRaw, gpsCombinedError,
  locationName, locationLoading,
  showCombinedInput,
  previewLat, previewLon, hasGpsPreview, canDeleteLocation,
  onCombinedInput, onGpsInput, normalizeGpsInput,
  deleteLocation, resetGps, validateGps,
} = useGpsEditor(meta, () => { if (panel.activePanel) panel.activePanel.dirty = true })

function onMapSetLocation({ lat, lon }) {
  if (isBatch.value) {
    batchGpsCombinedRaw.value = `${lat.toFixed(6)} ${lon.toFixed(6)}`
    onBatchGpsInput()
  } else {
    gpsLatitudeRaw.value  = lat.toFixed(6)
    gpsLongitudeRaw.value = lon.toFixed(6)
    onGpsInput('lat')
    onGpsInput('lon')
  }
}

// ── Location copy / paste ───────────────────────────────────────────────────
// Copy is offered only when the current selection has a single concrete GPS;
// paste is offered anywhere once something has been copied (stored in metaStore).
const canCopyLocation = computed(() =>
  isBatch.value
    ? (!batchAgg.value?.gps?.mixed && batchAgg.value?.gps?.lat != null)
    : hasGpsPreview.value
)

function copyLocation() {
  const loc = isBatch.value
    ? { lat: batchAgg.value?.gps?.lat, lon: batchAgg.value?.gps?.lon }
    : { lat: previewLat.value, lon: previewLon.value }
  metaStore.setCopiedLocation(loc)
}

function pasteLocation() {
  if (metaStore.copiedLocation) onMapSetLocation(metaStore.copiedLocation)
}

// Delete location — offered when the selection has a location to remove.
const showDeleteLocation = computed(() =>
  isBatch.value
    ? (batchAgg.value?.gps?.mixed || batchAgg.value?.gps?.lat != null)
    : canDeleteLocation.value
)

function onDeleteLocation() {
  if (isBatch.value) {
    batchGpsCombinedRaw.value   = ''
    batchGpsCombinedError.value = null
    batchGpsDelete.value        = true
    if (panel.activePanel) panel.activePanel.dirty = true
  } else {
    deleteLocation()
  }
}

// ── Custom locations (named lat/lon presets) ────────────────────────────────
const showSaveModal = ref(false)

// Name of the saved preset matching the current coords (6-decimal match), else ''.
const matchedCustomLocation = computed(() => {
  let lat, lon
  if (isBatch.value) {
    const agg = batchAgg.value?.gps
    const aggValid = agg && !agg.mixed && agg.lat != null
    // While the combined input still mirrors the aggregate, use the full-precision
    // coords (the DMS string shown there loses precision when re-parsed).
    if (aggValid && batchGpsCombinedRaw.value === formatBatchGps(agg.lat, agg.lon)) {
      lat = agg.lat; lon = agg.lon
    } else if (batchGpsParsed.value) {
      lat = batchGpsParsed.value.lat; lon = batchGpsParsed.value.lon
    } else if (aggValid) {
      lat = agg.lat; lon = agg.lon
    } else {
      return ''
    }
  } else {
    lat = previewLat.value; lon = previewLon.value
  }
  if (lat == null || lon == null) return ''
  const la = lat.toFixed(6), lo = lon.toFixed(6)
  const m = metaStore.savedLocations.find(l => l.lat.toFixed(6) === la && l.lon.toFixed(6) === lo)
  return m ? m.name : ''
})

const saveModalLat = computed(() => isBatch.value ? (batchAgg.value?.gps?.lat ?? null) : (previewLat.value ?? null))
const saveModalLon = computed(() => isBatch.value ? (batchAgg.value?.gps?.lon ?? null) : (previewLon.value ?? null))

function onSaveCustomLocation({ name, lat, lon }) {
  metaStore.addSavedLocation(name, lat, lon)
  showSaveModal.value = false
}

function onCustomLocationSelect(e) {
  const val = e.target.value
  if (val === '__save__') {
    // Open the modal and revert the select to its current display.
    if (canCopyLocation.value) showSaveModal.value = true
    e.target.value = matchedCustomLocation.value
    return
  }
  const loc = metaStore.savedLocations.find(l => l.name === val)
  if (loc) onMapSetLocation({ lat: loc.lat, lon: loc.lon })
}

// ── Editable fields ───────────────────────────────────────────────────────────
const edit = ref({
  dateTimeOriginal: null,
  imageDescription: '',
  artist: '',
  copyright: '',
  device: '',
})

function resetEdit() {
  if (!meta.value) return
  edit.value = {
    dateTimeOriginal: meta.value.dateTimeOriginal ?? null,
    imageDescription: meta.value.imageDescription ?? '',
    artist:           meta.value.artist ?? '',
    copyright:        meta.value.copyright ?? '',
    device:           [meta.value.make, meta.value.model].filter(Boolean).join(' '),
  }
  resetGps(meta.value)
  if (panel.activePanel) panel.activePanel.dirty = false
}

watch(meta, (m) => { if (m) resetEdit() }, { immediate: true })

async function save() {
  const { ok, lat, lon, deleteGps } = validateGps()
  if (!ok) return

  const origDevice = [meta.value?.make, meta.value?.model].filter(Boolean).join(' ')
  let make = null, model = null, deleteDevice = false
  if (edit.value.device !== origDevice) {
    if (edit.value.device === '') {
      deleteDevice = true
    } else {
      const split = splitDevice(edit.value.device)
      make  = split.make  || null
      model = split.model || null
    }
  }
  const savedSelectionLabel = selectionLabel.value
  showNotification('saving', 'Saving changes…', 0)
  await store.saveMetadata({
    dateTimeOriginal: edit.value.dateTimeOriginal || null,
    imageDescription: edit.value.imageDescription || null,
    artist:           edit.value.artist || null,
    copyright:        edit.value.copyright || null,
    gpsLatitude:      lat,
    gpsLongitude:     lon,
    deleteGps:        deleteGps || false,
    make,
    model,
    deleteDevice,
  })
  if (panel.activePanel?.error) {
    showNotification('error', panel.activePanel.error, 4000)
  } else {
    showNotification('success', `Saved to ${savedSelectionLabel}`)
  }
}

// ── Thumbnail source ──────────────────────────────────────────────────────────
const thumbSrc = computed(() => {
  const p = entry.value?.path
  if (!p) return null
  if (isVideo(p)) return null
  if (HEIC.has(fileExt(p))) {
    return thumbs.thumbCache[p] && thumbs.thumbCache[p] !== '__error__'
      ? thumbs.thumbCache[p]
      : null
  }
  return thumbs.directSrcCache[p] ?? convertFileSrc(p)
})

const videoError = ref(false)
watch(() => entry.value?.path, () => { videoError.value = false })

const videoSrc = computed(() => {
  const p = entry.value?.path
  if (!p) return null
  return thumbs.directSrcCache[p] ?? convertFileSrc(p)
})

const hasCameraInfo   = computed(() => meta.value && (meta.value.make || meta.value.model || meta.value.lensModel || meta.value.software))
const hasExposureInfo = computed(() => meta.value && (meta.value.exposureTime || meta.value.fNumber || meta.value.isoSpeed || meta.value.focalLength))

const hasExposureInfoBatch = computed(() => {
  const a = batchAgg.value
  return a && [a.exposureTime, a.fNumber, a.isoSpeed, a.focalLength, a.flash, a.whiteBalance, a.exposureMode, a.meteringMode].some(v => v != null)
})

</script>

<style scoped>
/* ── Panel ── */
.mbp-panel {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  z-index: 150;
  background: var(--bg-secondary);
  border-top: 1px solid var(--border-color);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  box-shadow: 0 -8px 32px rgba(0, 0, 0, 0.35);
}

/* ── Resize handle (top edge) ── */
.mbp-resize-handle {
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  height: 5px;
  cursor: row-resize;
  z-index: 10;
  transition: background var(--transition);
}
.mbp-resize-handle:hover,
.mbp-resize-handle:active {
  background: var(--color-accent);
  opacity: 0.5;
}

/* ── Slide transition ── */
.mbp-slide-enter-active,
.mbp-slide-leave-active {
  transition: transform 200ms ease, opacity 200ms ease;
}
.mbp-slide-enter-from,
.mbp-slide-leave-to {
  transform: translateY(100%);
  opacity: 0;
}

/* ── Header ── */
.mbp-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--space-3);
  height: 52px;
  border-bottom: 1px solid var(--border-color);
  flex-shrink: 0;
  gap: var(--space-3);
}

.mbp-left {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  flex: 0 0 auto;
  width: 180px;
}

.mbp-thumb-wrap {
  width: 36px;
  height: 36px;
  flex-shrink: 0;
  border-radius: var(--border-radius-sm);
  overflow: hidden;
  background: #111;
}

.mbp-thumb {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.mbp-thumb-placeholder {
  width: 100%;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  background: #1a1a1a;
}

.mbp-thumb-ext {
  font-size: 8px;
  font-weight: 700;
  color: var(--text-muted);
}

.mbp-file-info {
  min-width: 0;
  flex: 1;
}

.mbp-filename {
  font-size: var(--font-size-xs);
  font-weight: 600;
  color: var(--text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.mbp-filepath {
  font-size: 10px;
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin-top: 2px;
}

.mbp-close {
  width: 28px;
  height: 28px;
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.06);
  color: var(--text-muted);
  font-size: 13px;
  line-height: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  padding-bottom: 1px;
  flex-shrink: 0;
  transition: background var(--transition), color var(--transition);
}
.mbp-close:hover {
  background: rgba(255, 255, 255, 0.12);
  color: var(--text-primary);
}

/* ── Loading / error ── */
.mbp-loading {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  color: var(--text-muted);
  font-size: var(--font-size-xs);
}

@keyframes spin { to { transform: rotate(360deg); } }
.mbp-spinner {
  width: 18px;
  height: 18px;
  border: 2px solid rgba(255,255,255,0.1);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
  flex-shrink: 0;
}

.mbp-error {
  padding: var(--space-3) var(--space-4);
  color: var(--color-danger);
  font-size: var(--font-size-xs);
}

/* ── Sections wrapper ── */
.mbp-sections-wrap {
  flex: 1;
  overflow: hidden;
  position: relative;
  display: flex;
  flex-direction: column;
}

.mbp-sections {
  flex: 1;
  display: flex;
  flex-direction: row;
  gap: 0;
  overflow-x: auto;
  overflow-y: auto;
  scrollbar-width: thin;
  scrollbar-color: rgba(255,255,255,0.1) transparent;
}

/* ── Individual section column ── */
.mbp-section {
  flex: 0 0 220px;
  min-width: 180px;
  padding: var(--space-2) var(--space-3);
  border-right: 1px solid var(--border-color);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  overflow-y: auto;
  scrollbar-width: thin;
  scrollbar-color: rgba(255,255,255,0.1) transparent;
}
.mbp-section:last-child {
  border-right: none;
  flex: 1 0 220px;
}

/* Location section — wide, row layout (inputs left + map right) */
.mbp-section--location {
  flex: 1 0 300px;
  flex-direction: row;
  padding: 0;
  gap: 0;
  overflow: hidden;
}

/* Left sub-column: title + name + GPS inputs */
.mbp-location-left {
  width: 210px;
  flex-shrink: 0;
  padding: var(--space-2) var(--space-3);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  overflow-y: auto;
  border-right: 1px solid var(--border-color);
  scrollbar-width: thin;
  scrollbar-color: rgba(255,255,255,0.1) transparent;
}

/* Right sub-column: map fills all remaining space */
.mbp-location-map {
  flex: 1;
  min-width: 0;
  height: 100%;
  overflow: hidden;
}

/* Force MapPreview root to fill the available height */
.mbp-location-map :deep(.map-wrap) {
  height: 100% !important;
  margin-top: 0;
  border-radius: 0;
  border-top: none;
  border-bottom: none;
  border-right: none;
}

/* Details section — narrower, fixed width */
.mbp-section--details {
  flex: 0 0 200px;
  min-width: 160px;
}
.mbp-section--details:last-child {
  flex: 0 0 200px;
}

.mbp-section-title {
  font-size: 10px;
  font-weight: 700;
  color: var(--text-muted);
  text-transform: uppercase;
  letter-spacing: 0.6px;
  flex-shrink: 0;
  white-space: nowrap;
}

/* Location section header — title + copy/paste actions */
.mbp-location-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
}
.mbp-loc-actions {
  display: flex;
  gap: 4px;
}
.mbp-loc-btn {
  width: 22px;
  height: 22px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 12px;
  line-height: 1;
  padding: 0;
  border: 1px solid var(--border-color);
  border-radius: var(--border-radius-sm);
  background: var(--bg-secondary);
  color: var(--text-secondary);
  cursor: pointer;
  transition: background 0.15s, color 0.15s, border-color 0.15s;
}
.mbp-loc-btn:hover {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: #fff;
}
.mbp-loc-btn--danger:hover {
  background: var(--color-danger);
  border-color: var(--color-danger);
}

/* Custom locations */
.mbp-custom-loc {
  margin-top: var(--space-2);
}

/* ── Read-only rows ── */
.mbp-rows {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.mbp-row {
  display: flex;
  align-items: baseline;
  gap: var(--space-2);
  font-size: var(--font-size-xs);
}

.mbp-label {
  color: var(--text-muted);
  flex-shrink: 0;
  width: 72px;
  font-size: var(--font-size-xs);
}

.mbp-value {
  color: var(--text-secondary);
  word-break: break-word;
  font-size: var(--font-size-xs);
}
.mbp-value--muted {
  color: var(--text-muted);
  font-style: italic;
}

/* ── Editable rows ── */
.mbp-edit-rows {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.mbp-edit-row {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.mbp-edit-row .mbp-label {
  width: auto;
  font-size: 10px;
}

.mbp-input {
  width: 100%;
  height: 26px;
  padding: 0 7px;
  background: var(--bg-card);
  border: 1px solid var(--border-color);
  border-radius: var(--border-radius-sm);
  color: var(--text-primary);
  font-size: var(--font-size-xs);
  outline: none;
  transition: border-color var(--transition);
  box-sizing: border-box;
}
.mbp-input:focus { border-color: var(--color-accent); }
.mbp-input::placeholder { color: var(--text-muted); }
.mbp-input--error { border-color: var(--color-danger) !important; }

/* datetime-local color fix */
.mbp-input[type="datetime-local"]::-webkit-calendar-picker-indicator {
  filter: invert(0.6);
  cursor: pointer;
}

.mbp-gps-col {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}
.mbp-gps-col .mbp-edit-row {
  flex: 1 1 0;
  min-width: 0;
}
.mbp-gps-col .mbp-gps-error {
  flex: 1 1 100%;
}

.mbp-gps-error {
  font-size: 10px;
  color: var(--color-danger);
  margin-top: 2px;
}

/* ── Floating action bar ── */
.mbp-float-bar {
  position: absolute;
  bottom: 0;
  right: 0;
  z-index: 20;
  padding: 8px var(--space-3);
  background: var(--bg-secondary);
  border-top: 1px solid var(--border-color);
  border-left: 1px solid var(--border-color);
  box-shadow: 0 -4px 16px rgba(0, 0, 0, 0.25);
  border-radius: var(--border-radius-md) 0 0 0;
}

.mbp-bar-enter-active,
.mbp-bar-leave-active {
  transition: transform 180ms ease, opacity 180ms ease;
}
.mbp-bar-enter-from,
.mbp-bar-leave-to {
  transform: translateY(100%);
  opacity: 0;
}

.mbp-actions {
  display: flex;
  gap: var(--space-2);
}

.mbp-btn {
  padding: 5px var(--space-3);
  border-radius: var(--border-radius-sm);
  font-size: var(--font-size-xs);
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--transition), color var(--transition), opacity var(--transition);
}
.mbp-btn:disabled { opacity: 0.5; cursor: not-allowed; }

.mbp-btn-ghost {
  background: transparent;
  color: var(--text-secondary);
  border: 1px solid var(--border-color);
}
.mbp-btn-ghost:hover:not(:disabled) { background: var(--bg-card); }

.mbp-btn-primary {
  background: var(--color-accent);
  color: #fff;
  border: none;
}
.mbp-btn-primary:hover:not(:disabled) { opacity: 0.85; }

/* ── Save notification modal ── */
.mbp-notify-overlay {
  position: fixed;
  inset: 0;
  z-index: 9999;
  display: flex;
  align-items: center;
  justify-content: center;
  pointer-events: none;
}
.mbp-notify-card {
  pointer-events: auto;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 14px 22px;
  border-radius: var(--border-radius-lg);
  background: var(--bg-secondary);
  box-shadow: 0 8px 32px rgba(0,0,0,0.5);
  border: 1px solid var(--border-color);
  font-size: var(--font-size-sm);
  font-weight: 500;
  cursor: pointer;
}
.mbp-notify-icon {
  font-size: 16px;
  line-height: 1;
}
.mbp-notify--success { border-color: var(--color-success); color: var(--color-success); }
.mbp-notify--error   { border-color: var(--color-danger);  color: var(--color-danger);  }
.mbp-notify--saving  { border-color: var(--border-color);  color: var(--text-secondary); }

.mbp-notify-spinner {
  width: 16px;
  height: 16px;
  border: 2px solid rgba(255,255,255,0.15);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: spin 0.7s linear infinite;
  flex-shrink: 0;
}

.mbp-notify-enter-active,
.mbp-notify-leave-active {
  transition: opacity 0.2s ease, transform 0.2s ease;
}
.mbp-notify-enter-from,
.mbp-notify-leave-to {
  opacity: 0;
  transform: scale(0.92);
}

.mbp-save-notice {
  font-size: 10px;
  color: var(--text-muted);
  opacity: 0.7;
  margin-top: var(--space-1);
}

/* ── Batch mode ── */
.mbp-batch-icon {
  width: 36px;
  height: 36px;
  flex-shrink: 0;
  border-radius: var(--border-radius-sm);
  background: rgba(var(--color-accent-rgb, 99, 102, 241), 0.15);
  border: 1px solid var(--color-accent);
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--color-accent);
  font-size: 16px;
}

.mbp-various-hint {
  font-size: 10px;
  color: var(--text-muted);
  font-style: italic;
}
</style>
