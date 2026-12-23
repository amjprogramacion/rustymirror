// null leaves a tag untouched (including mixed batch values). ExifTool
// needs an empty string to remove a previously populated tag.
export function detailChanges(edit, original) {
  function changed(field) {
    const value = edit[field]
    return value == null || value === (original[field] ?? '') ? null : value
  }

  return {
    imageDescription: changed('imageDescription'),
    artist: changed('artist'),
    copyright: changed('copyright'),
  }
}

// Match the precision used by the map and saved locations. EXIF stores
// coordinates as fractions, so a round trip can change the last digits.
function sameCoordinate(a, b) {
  return a != null && b != null && a.toFixed(6) === b.toFixed(6)
}

export function batchChanges(entries, originals, update) {
  const pending = []
  const device = data => [data.make, data.model].filter(Boolean).join(' ')
  const selectedDevice = device(update)
  entries.forEach(({ path }, index) => {
    const original = originals[index]
    const changes = {}
    for (const [field, value] of Object.entries(detailChanges(update, original))) {
      if (value != null) changes[field] = value
    }

    if (update.dateTimeOriginal && update.dateTimeOriginal.slice(0, 19) !== original.dateTimeOriginal?.slice(0, 19)) {
      changes.dateTimeOriginal = update.dateTimeOriginal
    }

    if (update.deleteDevice) {
      if (original.make || original.model) changes.deleteDevice = true
    } else if (selectedDevice && selectedDevice !== device(original)) {
      if (update.make != null && update.make !== original.make) changes.make = update.make
      if (update.model != null && update.model !== original.model) changes.model = update.model
    }

    if (update.deleteGps) {
      if (original.gpsLatitude != null || original.gpsLongitude != null || original.gpsAltitude != null) {
        changes.deleteGps = true
      }
    } else if (update.gpsLatitude != null && update.gpsLongitude != null &&
      (!sameCoordinate(update.gpsLatitude, original.gpsLatitude) ||
       !sameCoordinate(update.gpsLongitude, original.gpsLongitude))) {
      changes.gpsLatitude = update.gpsLatitude
      changes.gpsLongitude = update.gpsLongitude
    }

    if (Object.keys(changes).length) pending.push({ path, update: changes })
  })
  return pending
}
