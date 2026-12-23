import { invoke } from '@tauri-apps/api/core'
import { errorMessage } from './errors.js'

// Pause between files. Never interrupt ExifTool while it is replacing a file.
export function askToStop(progress) {
  if (progress.prompt || progress.decision || progress.finishing) return
  progress.prompt = new Promise(resolve => {
    progress.choose = decision => {
      progress.decision = decision
      progress.prompt = null
      progress.choose = null
      resolve()
    }
  })
}

export async function runMetadataSave(pending, progress) {
  const changes = new Map()
  const written = []
  const errors = []
  progress.inFlight = 1
  const id = await invoke('start_metadata_save')
  progress.inFlight = 0
  try {
    for (const { path, update } of pending) {
      if (progress.prompt) await progress.prompt
      if (progress.decision) break
      progress.inFlight++
      try {
        await invoke('write_metadata', { id, path, update })
        written.push(path)
        progress.saved++
      } catch (e) {
        errors.push(errorMessage(e))
      } finally {
        progress.processed++
        progress.inFlight--
      }
    }
    if (progress.prompt) await progress.prompt
    // Keep reads bounded so cancelling a refresh doesn't leave the entire
    // selection queued. Publish changes only after the user commits them.
    Object.assign(progress, { refreshing: true, processed: 0, total: written.length })
    let next = 0
    async function refresh() {
      while (next < written.length) {
        if (progress.prompt) await progress.prompt
        if (progress.decision === 'revert' || next >= written.length) return
        const path = written[next++]
        progress.inFlight++
        try {
          changes.set(path, await invoke('read_metadata', { path }))
        } catch (e) {
          errors.push(errorMessage(e))
        } finally {
          progress.processed++
          progress.inFlight--
        }
      }
    }
    await Promise.all(Array.from({ length: Math.min(4, written.length) }, refresh))
  } finally {
    if (progress.prompt) await progress.prompt
    progress.finishing = true
    const revert = progress.decision === 'revert'
    const failures = await invoke('finish_metadata_save', { id, revert })
    if (revert) changes.clear()
    if (failures.length) {
      const task = revert ? 'restore originals' : 'remove backups'
      errors.unshift(`Could not ${task} for ${failures.length} file(s). ${failures[0]}`)
    }
  }
  let message = null
  if (progress.decision) {
    const action = progress.decision === 'revert' ? 'reverted' : 'kept'
    message = written.length ? `Stopped. Changes ${action} for ${written.length} file(s).` : 'Stopped before saving any files.'
  }
  return { changes, message, error: errors[0] ?? null }
}
