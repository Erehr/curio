// Native host adapter for the built-in reader: answers the same calls the reader engines expect, directly through Curio's IPC, file URLs, toasts and AppMenu without plugin iframe roundtrips.
import { call as callNow, callFor } from '../platform/ipc.js'
import { archiveEntryUrl, originalUrl } from '../platform/fileUrls.js'
import { isAway, parseDates } from './readstate.js'
import { copyText } from '../platform/clipboard.js'
import { toast } from '../app/notify.js'
import { S } from '../app/state.js'
import { canKeep, copyOp } from '../library/offline.js'

// whether something read may still wait on this device for the library's computer, also from before the app was started
let waiting = canKeep
let sending = null
/** How long an item waits to open for what goes first. */
const SEND_MS = 5000

const verOf = (id) => S.items.get(id)?.thumb_ver || 0

export function createReaderHost({ showMenu, setTools }) {
  const { opened } = S.startup
  const call = callFor(opened)
  // what is left to save as another library opens is of this one, and nobody's any more
  const late = (e) => {
    if (S.startup.opened === opened) throw e
  }
  // what the library had of each item when it last answered, which reading noted while it is away is joined with
  const there = new Map()
  const had = (id, what) => there.set(id, { ...there.get(id), ...what })
  /** What a change says that the library has now. */
  const says = ({ record, fields }) => (record ? { at: record.at || 0 } : { ...('read_state' in fields && { status: fields.read_state || '' }), ...('read_date' in fields && { days: parseDates(fields.read_date) }) })
  /** Saves what was read; while the library's computer can't be reached it waits on this device. */
  async function save(id, change, send) {
    try {
      const r = await send()
      had(id, says(change))
      return r
    } catch (e) {
      const { item, at = 0, status = '', days = [] } = there.get(id) || {}
      if (!isAway(e) || !canKeep || !item || S.startup.opened !== opened) return late(e)
      waiting = true
      await copyOp('read', { reading: { item, at, status, days, ...change } })
    }
  }
  /** What was read here goes first, so that the item opens where it was left. */
  const sent = () => {
    if (!waiting || S.copyFrom || S.linkLost) return null
    const send = copyOp('send').then(() => (waiting = false), () => {})
    return (sending ||= Promise.race([send, new Promise((ok) => setTimeout(ok, SEND_MS))]).finally(() => (sending = null)))
  }
  return {
    archive: {
      list: ({ id, sizes }) => call('archive.list', { id, ...(sizes === false ? { sizes: false } : {}) }),
      entry: async ({ id, name }) => {
        const r = await fetch(archiveEntryUrl(id, name, 0, verOf(id)))
        if (!r.ok) throw new Error(`Archive entry ${name} (${r.status})`)
        return r.blob()
      },
      entryUrl: ({ id, name, size }) => Promise.resolve({ url: archiveEntryUrl(id, name, size || 0, verOf(id)) }),
    },
    item: {
      fileUrl: ({ id }) => Promise.resolve({ url: originalUrl(id, verOf(id)) }),
      get: async ({ id }) => {
        await sent()
        const it = await call('item.get', { id })
        had(id, { item: it.id, status: it.fields?.read_state || '', days: parseDates(it.fields?.read_date) })
        return it
      },
      update: ({ ids, fields }) => save(ids[0], { fields }, () => call('item.update', { ids, fields })),
      setThumbnail: ({ ids, data }) => call('item.setThumbnail', { ids, data }),
      add: {
        fromBytes: (args) => call('item.add.fromBytes', args),
      },
    },
    app: {
      // a browser doesn't tell which it has
      fonts: async () => (S.can.app ? callNow('app.fonts') : []),
      openUrl: ({ url }) => callNow('open_url', { url }),
    },
    clipboard: {
      writeText: ({ text }) => copyText(text),
    },
    ui: {
      notify: ({ text, severity }) => toast(text, severity || 'info'),
      menu: ({ items }) => showMenu(items),
    },
    plugin: {
      itemState: {
        get: async ({ id }) => {
          await sent()
          const value = await call('reader_state_get', { id })
          had(id, { at: Number(value?.at) || 0 })
          return { value }
        },
        set: ({ id, value }) => save(id, { record: value }, () => call('reader_state_set', { id, value })),
      },
    },
    viewer: {
      setTools: (tools) => setTools(tools),
    },
  }
}
