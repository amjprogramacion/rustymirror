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
