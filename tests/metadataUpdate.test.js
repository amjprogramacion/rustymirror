import assert from 'node:assert/strict'
import test from 'node:test'
import { batchChanges } from '../src/utils/metadataUpdate.js'

const entries = [{ path: 'a.jpg' }, { path: 'b.jpg' }]
const location = { gpsLatitude: 39.123456, gpsLongitude: -0.654321 }

test('skip matching GPS at saved-location precision and preserve file order', () => {
  const near = { ...location, gpsLatitude: 39.123456002 }
  const other = { ...location, gpsLongitude: 0 }
  assert.deepEqual(batchChanges(entries, [near, other], location), [{ ...entries[1], update: location }])
  assert.deepEqual(batchChanges(entries, [near, location], location), [])
})

test('write only the fields that differ for each photo', () => {
  const artist = { artist: 'Example' }
  assert.deepEqual(batchChanges(entries, [location, artist], { ...location, ...artist }), [
    { ...entries[0], update: artist },
    { ...entries[1], update: location },
  ])
})

test('skip missing fields on deletion and treat zero coordinates as present', () => {
  const clear = { deleteGps: true, deleteDevice: true, copyright: '' }
  const photo = { gpsLatitude: 0, gpsLongitude: 0, make: 'Camera', copyright: 'Author' }
  assert.deepEqual(batchChanges(entries, [{}, photo], clear), [{ ...entries[1], update: clear }])
})

test('skip matching capture dates and devices', () => {
  const update = { dateTimeOriginal: '2026-12-12T12:29:37', make: 'A', model: 'B' }
  assert.deepEqual(batchChanges(entries, [update, { make: 'A' }], update), [
    { ...entries[1], update: { dateTimeOriginal: update.dateTimeOriginal, model: 'B' } },
  ])
})
