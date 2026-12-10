import { open } from '@tauri-apps/plugin-dialog'

export function useFolderPicker() {
  async function pickDirectories(onPicked) {
    const paths = await open({ directory: true, multiple: true })
    for (const path of paths ?? []) onPicked(path)
  }

  async function pickDirectory(onPicked) {
    const path = await open({ directory: true, multiple: false })
    if (path) onPicked(path)
  }
  return { pickDirectories, pickDirectory }
}
