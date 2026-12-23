// The lists every window and device on a library shares, each kept in a settings file of the library: saved filters and Actions. A window sends the entry it changes and never the list, which may be older here than there.
import { S } from '../app/state.js'
import { run } from '../app/notify.js'
import { call } from '../platform/ipc.js'

// each file, and where its list is in `S`
const LISTS = { 'filter-sets': 'savedFilters', actions: 'actions' }

// an answer that comes after one to a later question is older than what is shown
let asked = 0
const shown = {}
async function show(name, answer) {
  const turn = ++asked
  const list = await answer
  if (turn < shown[name]) return
  shown[name] = turn
  S[LISTS[name]] = Array.isArray(list) ? list : []
}

/** Reads a list again: any window's change is told as the `lib` event `list`. */
export const loadList = (name) => show(name, call('library_json', { name, set: null })).catch(() => {})
export const loadLists = () => Promise.all(Object.keys(LISTS).map(loadList))

/** Keeps an entry in the place of the one with its id; a new one follows the one with the id `after`, or comes last. */
export const keepEntry = (name, entry, after) => show(name, run('library_entry', { name, id: entry.id, entry, after }))
export const removeEntry = (name, id) => show(name, run('library_entry', { name, id }))
