import { onBeforeUnmount, shallowRef, watch } from 'vue'

// Hit-test the full filtered grid, including rows outside the rendered window.
export function useAreaSelection(gridEl, columns, meta, bottomInset) {
  const rectangle = shallowRef(null)
  const preview = shallowRef(null)
  let drag = null
  let frame = 0

  function start(event) {
    const el = gridEl.value
    if (drag || event.button !== 0 || !event.isPrimary || event.pointerType === 'touch' ||
        event.target.closest('.card, button, input, label')) return
    const bounds = el.getBoundingClientRect()
    const x = event.clientX - bounds.left
    const y = event.clientY - bounds.top
    if (x >= el.clientWidth || y >= el.clientHeight) return // native scrollbars
    const grid = el.querySelector('.cards-grid')
    const card = grid?.querySelector('.card')
    if (!card) return

    const layout = grid.getBoundingClientRect()
    const style = getComputedStyle(grid)
    const gapX = parseFloat(style.columnGap)
    const gapY = parseFloat(style.rowGap)
    drag = {
      el, id: event.pointerId, startX: x + el.scrollLeft, startY: y + el.scrollTop,
      clientX: event.clientX, clientY: event.clientY,
      gridX: layout.left - bounds.left + el.scrollLeft, gridY: layout.top - bounds.top + el.scrollTop,
      gapX, gapY, stepX: (layout.width + gapX) / columns.value, stepY: card.getBoundingClientRect().height + gapY,
      base: event.ctrlKey || event.metaKey ? new Set(meta.selected) : new Set(),
    }
    el.setPointerCapture(event.pointerId)
    event.preventDefault()
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', finish)
    window.addEventListener('pointercancel', cancelPointer)
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('blur', cancel)
  }

  function draw(autoScroll) {
    const { el, clientX, clientY, startX, startY, gridX, gridY, gapX, gapY, stepX, stepY } = drag
    const bounds = el.getBoundingClientRect()
    const y = clientY - bounds.top
    const height = Math.max(0, el.clientHeight - bottomInset())
    const edge = Math.min(32, height / 4)
    const previousTop = el.scrollTop
    if (autoScroll) {
      if (y < edge) el.scrollTop -= Math.min(24, Math.ceil((edge - y) / 2))
      else if (y > height - edge) el.scrollTop += Math.min(24, Math.ceil((y - height + edge) / 2))
    }
    const endX = Math.max(0, Math.min(el.clientWidth, clientX - bounds.left)) + el.scrollLeft
    const endY = Math.max(0, Math.min(height, y)) + el.scrollTop
    const left = Math.min(startX, endX), right = Math.max(startX, endX)
    const top = Math.min(startY, endY), bottom = Math.max(startY, endY)
    rectangle.value = { left: left + 'px', top: top + 'px', width: (right - left) + 'px', height: (bottom - top) + 'px' }

    const items = meta.filteredImages
    const cols = columns.value
    // Start after any gutter under the leading edge and stop at the last touched card.
    const firstCol = Math.max(0, Math.floor((left - gridX + gapX) / stepX))
    const lastCol = Math.min(cols - 1, Math.ceil((right - gridX) / stepX) - 1)
    const firstRow = Math.max(0, Math.floor((top - gridY + gapY) / stepY))
    const lastRow = Math.min(Math.ceil(items.length / cols), Math.ceil((bottom - gridY) / stepY)) - 1
    const paths = new Set(drag.base)
    for (let row = firstRow; row <= lastRow; row++) {
      for (let col = firstCol; col <= lastCol && row * cols + col < items.length; col++) {
        paths.add(items[row * cols + col].path)
      }
    }
    preview.value = paths
    if (el.scrollTop !== previousTop) schedule()
  }

  function schedule() {
    if (frame || !drag) return
    frame = requestAnimationFrame(() => { frame = 0; draw(true) })
  }

  function move(event) {
    if (drag?.id !== event.pointerId) return
    drag.clientX = event.clientX
    drag.clientY = event.clientY
    if (!rectangle.value && !frame) {
      const bounds = drag.el.getBoundingClientRect()
      const dx = event.clientX - bounds.left + drag.el.scrollLeft - drag.startX
      const dy = event.clientY - bounds.top + drag.el.scrollTop - drag.startY
      if (Math.hypot(dx, dy) < 4) return
    }
    schedule()
  }

  function finish(event) {
    if (drag?.id !== event.pointerId) return
    move(event)
    if (rectangle.value || frame) {
      draw(false)
      meta.selected = preview.value
    } else if (meta.selected.size && !event.ctrlKey && !event.metaKey) {
      // Only clear on release so starting a selection rectangle keeps its base.
      meta.clearSelection()
    }
    cancel()
  }

  function cancel() {
    if (!drag) return
    const { el, id } = drag
    drag = null
    if (el.hasPointerCapture(id)) el.releasePointerCapture(id)
    cancelAnimationFrame(frame)
    frame = 0
    rectangle.value = preview.value = null
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', finish)
    window.removeEventListener('pointercancel', cancelPointer)
    window.removeEventListener('keydown', onKeyDown)
    window.removeEventListener('blur', cancel)
  }

  function onKeyDown(event) {
    if (event.key === 'Escape') cancel()
  }

  function cancelPointer(event) {
    if (drag?.id === event.pointerId) cancel()
  }

  watch([gridEl, columns, () => meta.filteredImages], cancel)
  onBeforeUnmount(cancel)

  function onScroll() {
    if (rectangle.value) schedule()
  }

  return { rectangle, preview, start, cancelPointer, onScroll }
}
