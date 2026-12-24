// The storage the phone's apps share, where its photos are, for a library the app for Android keeps on the phone (src/android/storage.rs).
import { ref, watch } from 'vue'
import { call } from '../platform/ipc.js'
import { onPhone, startAnew } from '../platform/webBridge.js'
import { S } from '../app/state.js'
import { run, toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'

/** What Android lets the app do there: `all`, `pictures` or `chosen` to look at pictures and videos, or `nothing`. `ask`, `all` or `pictures`, puts it to the person first. */
export const storageAccess = (ask = null) => call('storage_access', { ask })

/** Whether the app may read and write files outside its own storage; asks the person when it may not yet, and says so when they don't let it. */
export async function allFiles() {
  if ((await storageAccess()) === 'all' || (await storageAccess('all')) === 'all') return true
  toast(t('library.phone.storage.refused'), 'error')
  return false
}

/** Sets what Curio may do to a location's files, for which Android has to let it change files at all. */
export async function setLocationAccess(id, access) {
  if (onPhone && access !== 'read_only' && !(await allFiles())) return
  return run('location.setAccess', { id, access })
}

/** Whether locations are closed to the app, since Android no longer lets it see their files. */
export const closed = ref(false)
if (onPhone) {
  watch(() => S.sidebar.roots.some((r) => !r.online), async (away) => {
    closed.value = away && (await storageAccess().catch(() => null)) === 'nothing'
  }, { immediate: true })
}

/** Whether the library on show is on its way to another place on the phone, and closed until it is there. */
export const moving = ref(false)
export async function moveLibrary(path, to) {
  if (!(await allFiles())) return
  moving.value = true
  await run('move_library', { path, to }).then(startAnew).catch(() => {})
  moving.value = false
}

const NAMES = [
  [/\/DCIM\/Camera$/, () => t('library.phone.storage.camera')],
  [/\/Screenshots$/, () => t('library.phone.storage.screenshots')],
  [/^\/storage\/emulated\/\d+\/Download$/, () => t('library.phone.storage.downloads')],
  [/^\/storage\/emulated\/\d+\/Documents$/, () => t('library.phone.storage.documents')],
]
/** A folder of the phone by the name people know it by. */
export const folderName = (path) => NAMES.find(([re]) => re.test(path))?.[1]() ?? path.slice(path.lastIndexOf('/') + 1)
/** Where it is, as the phone's own file app has it. */
export const folderPlace = (path) => path.replace(/^\/storage\/(emulated\/\d+\/?)?/, '')
