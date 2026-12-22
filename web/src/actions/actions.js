// Actions: named lists of steps run on the selected items with one click or key. The first five steps are
// the common ones first; the others extend them.
import { S } from '../app/state.js'
import { edit } from '../library/edits.js'
import { invalidateItems } from '../library/results.js'
import { loadDetail } from '../library/selection.js'
import { run, toast } from '../app/notify.js'
import { call, errorText } from '../platform/ipc.js'
import { t } from '../shared/i18n.js'
import { openTool } from '../tools/tools.js'
import { openDownloads } from '../tools/downloads.js'
import { openPluginWindow } from '../plugins/pluginActions.js'

// each step's type and what it takes; its name is `actions.steps.<type>` in the catalogs
export const STEP_TYPES = [
  ['folders_add', 'folders'],
  ['folders_clear', null],
  ['tags_add', 'tags'],
  ['tags_clear', null],
  ['rating', 'rating'],
  ['tags_remove', 'tags'],
  ['folders_remove', 'folders'],
  ['note_set', 'text'],
  ['note_append', 'text'],
  ['url_set', 'text'],
  ['field_set', 'field'],
  ['rotate', null],
  ['thumb_refresh', null],
  ['colors_refresh', null],
  ['metadata_refresh', null],
  ['open_window', 'window'],
  ['auto_import', 'watch'],
  ['trash', null],
]

export const stepValue = (type) => STEP_TYPES.find((s) => s[0] === type)?.[1]
export const newStep = (type = 'tags_add') => ({ type, tags: [], folders: [], ratingKind: 'stars', rating: 5, flag: 'on', text: '', field: '', value: '', window: '', watch: '' })

export async function loadActions() {
  const list = await call('library_json', { name: 'actions', set: null }).catch(() => [])
  S.actions = Array.isArray(list) ? list : []
}
export function saveActions() {
  return run('library_json', { name: 'actions', set: S.actions })
}

/** Turn one item by a quarter, the way Settings says. */
export async function rotateItem(id, { item = S.items.get(id), bump = true } = {}) {
  const it = item || (await call('item_summaries', { ids: [id] }).catch(() => []))[0] || null
  // a read-only location keeps its files as they are, so only the view turns
  if (S.ui.imageRotation === 'file' && !it?.read_only) return call('item.rotateFile', { id })
  const degrees = ((it?.rotation || 0) + 90) % 360
  const cached = S.items.get(id)
  if (cached) cached.rotation = degrees
  if (bump) S.itemsVer++
  return call('item.rotate', { ids: [id], degrees })
}

async function runStep(step, ids) {
  switch (step.type) {
    case 'tags_add':
      if (step.tags.length) await edit.addTags(ids, step.tags)
      return
    case 'tags_clear':
      await edit.clearTags(ids)
      return
    case 'tags_remove':
      for (const name of step.tags) {
        const tag = S.sidebar.tags.find((x) => x.name === name)
        if (tag) await edit.removeTag(ids, tag.id)
      }
      return
    case 'folders_add':
      for (const id of step.folders) await edit.folder('add', { id, ids })
      return
    case 'folders_remove':
      for (const id of step.folders) await edit.folder('unadd', { id, ids })
      return
    case 'folders_clear':
      await edit.folder('clear', { ids })
      return
    case 'rating': {
      const kind = step.ratingKind || 'stars'
      if (kind === 'stars') return edit.rating(ids, Number(step.rating))
      const flag = step.flag || 'on'
      if (flag === 'on' || flag === 'off') return edit[kind](ids, flag === 'on')
      const missing = ids.filter((id) => !S.items.has(id) && S.detail?.asset?.id !== id)
      const fetched = missing.length ? new Map((await call('item_summaries', { ids: missing }).catch(() => [])).map((r) => [r.id, r])) : null
      const allOn = ids.every((id) => (S.items.get(id) || (S.detail?.asset?.id === id ? S.detail.asset : null) || fetched?.get(id))?.[kind])
      return edit[kind](ids, !allOn)
    }
    case 'note_set':
      await edit.text(ids, 'annotation', step.text)
      return
    case 'note_append':
      {
        const brief = await call('assets_brief', { ids })
        const byNote = new Map()
        for (const id of ids) {
          const note = [brief[id]?.annotation, step.text].filter(Boolean).join('\n')
          let arr = byNote.get(note)
          if (!arr) byNote.set(note, (arr = []))
          arr.push(id)
        }
        for (const [note, same] of byNote) await edit.text(same, 'annotation', note)
      }
      return
    case 'url_set':
      await edit.text(ids, 'url', step.text)
      return
    case 'field_set':
      if (step.field) await edit.field(ids, step.field, step.value)
      return
    case 'rotate': {
      const missing = ids.filter((id) => !S.items.has(id))
      const fetched = missing.length ? new Map((await call('item_summaries', { ids: missing }).catch(() => [])).map((r) => [r.id, r])) : null
      for (const id of ids) await rotateItem(id, { item: S.items.get(id) || fetched?.get(id), bump: false }).catch((e) => toast(errorText(e), 'error'))
      S.itemsVer++
      return
    }
    case 'thumb_refresh':
      invalidateItems(ids)
      await call('item.refreshThumbnail', { ids })
      return
    case 'colors_refresh':
      await call('item.refreshPalette', { ids })
      return
    case 'metadata_refresh':
      await call('field.rescan', { items: ids, mode: 'all' })
      return
    case 'open_window':
      if (step.window) await openStepWindow(step.window, ids)
      return
    case 'auto_import': {
      const watchIds = step.watch ? [step.watch] : await runnableWatchIds()
      if (!watchIds.length) return toast(t('actions.noAutoImportFolders'), 'warn')
      for (const id of watchIds) await call('auto_import_run', { id })
      return
    }
    case 'trash':
      await edit.trash(ids, true)
      return
  }
  // a plugin's program (`where: step`), waited for so the next step sees what it did
  if (step.type.startsWith('plugin:')) {
    await call('plugin_op', { op: 'run', id: step.type.slice(7), enabled: null, granted: null, ids })
    invalidateItems(ids)
  }
}

async function openStepWindow(target, ids) {
  if (target === 'tool:downloads') return openDownloads()
  if (target === 'tool:duplicates') return openTool('duplicates', ids, { action: 'find' })
  if (target === 'tool:rename') return openTool('rename', ids)
  if (target === 'tool:compare') return openTool('compare', ids.slice(0, 2))
  if (target.startsWith('plugin:')) {
    const rest = target.slice(7)
    const slash = rest.indexOf('/')
    if (slash > 0) return openPluginWindow(rest.slice(0, slash), rest.slice(slash + 1))
  }
}

async function runnableWatchIds() {
  const r = await call('auto_import_get')
  return (r?.watches || []).filter((w) => w.allowed && !w.problem && !w.offline).map((w) => w.id)
}

function stepNeedsItems(step) {
  if (step.type === 'open_window' || step.type === 'auto_import') return false
  if (step.type.startsWith('plugin:')) {
    const key = step.type.slice(7)
    const a = (S.contrib.actions || []).find((x) => `${x.plugin}::${x.id}` === key)
    if (a?.selection === 'any') return false
  }
  return true
}

export async function runUserAction(a) {
  const ids = [...S.selected]
  const needsItems = a.steps.some(stepNeedsItems)
  if (needsItems && !ids.length) return toast(t('common.selectFirst'), 'error')
  try {
    for (const step of a.steps) await runStep(step, ids)
    if (needsItems) {
      toast(t('actions.done', { name: a.name, count: ids.length }))
      loadDetail()
    }
  } catch (e) {
    toast(errorText(e), 'error')
  }
}
