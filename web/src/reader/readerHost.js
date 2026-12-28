// Native host adapter for the built-in reader: answers the same calls the reader engines expect, directly through Curio's IPC, file URLs, toasts and AppMenu without plugin iframe roundtrips.
import { call as callNow, callFor } from '../platform/ipc.js'
import { archiveEntryUrl, originalUrl } from '../platform/fileUrls.js'
import { copyText } from '../platform/clipboard.js'
import { toast } from '../app/notify.js'
import { S } from '../app/state.js'

const verOf = (id) => S.items.get(id)?.thumb_ver || 0

export function createReaderHost({ showMenu, setTools }) {
  const { opened } = S.startup
  const call = callFor(opened)
  // what is left to save as another library opens is of this one, and nobody's any more
  const late = (e) => {
    if (S.startup.opened === opened) throw e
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
      get: ({ id }) => call('item.get', { id }),
      update: ({ ids, fields }) => call('item.update', { ids, fields }).catch(late),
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
        get: ({ id }) => call('reader_state_get', { id }).then((value) => ({ value })),
        set: ({ id, value }) => call('reader_state_set', { id, value }).catch(late),
      },
    },
    viewer: {
      setTools: (tools) => setTools(tools),
    },
  }
}
