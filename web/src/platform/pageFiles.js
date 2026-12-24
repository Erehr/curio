// Files for a library on another computer: picked, dropped or pasted, each as `{ file, path }` with `path` the folders it was in.
import { call } from './ipc.js'
import { remote, windowed } from './webBridge.js'

const input = (set) => Object.assign(document.createElement('input'), { type: 'file', ...set })

/** Files the person picks, or all of a folder's; none when they change their mind. */
export const pickFiles = ({ folder = false, accept = '', many = true } = {}) => new Promise((ok) => {
  const i = input({ multiple: many && !folder, webkitdirectory: folder, accept })
  i.onchange = () => ok([...i.files].map((file) => ({ file, path: file.webkitRelativePath.split('/').slice(0, -1) })))
  i.oncancel = () => ok([])
  i.click()
})

/** A picture of this device the person picks for a thumbnail or cover, as the operations take it: its `path`, or its `data` where the library is elsewhere. */
export async function pickPicture() {
  if (!remote) {
    const paths = await call('pick', { kind: 'image' })
    return paths && { path: paths[0] }
  }
  const [picked] = await pickFiles({ accept: 'image/*', many: false })
  if (!picked) return null
  return new Promise((ok, fail) => {
    const r = new FileReader()
    r.onload = () => ok({ data: r.result })
    r.onerror = () => fail(r.error)
    r.readAsDataURL(picked.file)
  })
}

async function* under(entry, path) {
  if (entry.isFile) {
    yield { file: await new Promise((ok, fail) => entry.file(ok, fail)), path }
    return
  }
  const reader = entry.createReader()
  for (;;) {
    // a hundred at a time, until none are left
    const some = await new Promise((ok, fail) => reader.readEntries(ok, fail))
    if (!some.length) return
    for (const e of some) yield* under(e, [...path, entry.name])
  }
}

/** A file of this computer the shell lets a window of Curio's read, as `File` as sending one needs it. */
class OwnFile {
  constructor({ name, size, changed }, batch, n) {
    Object.assign(this, { name, size, batch, url: `${batch}/${n}`, lastModified: changed })
  }

  // an empty part is asked for as well: the file may have something in it by now
  slice(from, to) {
    const end = Math.max(from, Math.min(to, this.size))
    const blob = async () => {
      const r = await fetch(`${this.url}/${from}/${end}`, { cache: 'no-store' })
      if (!r.ok) throw { code: r.status === 409 ? 'changed' : 'unreachable', message: `${r.status} ${r.statusText}` }
      const part = await r.blob()
      if (part.size !== end - from) throw { code: 'unreachable', message: 'cut short' }
      return part
    }
    return { size: end - from, blob, arrayBuffer: async () => (await blob()).arrayBuffer() }
  }
}

/** The files at these paths of this computer and those in the folders among them, as a drop in a browser brings them. Whoever asks lets go of them in the end (`letGoOf`). Those another window handed over as assets of its library are apart in `assets`. */
export async function ownFiles(paths) {
  const { address, files, assets } = await call('network_files', { paths })
  return { assets, files: files.map(({ path, ...f }, n) => ({ file: new OwnFile(f, address, n), path })) }
}

/** These files were sent or never will be, so the shell needn't know them any more; a browser's own need nothing. */
export function letGoOf(files) {
  for (const batch of new Set(files.map((f) => f.file.batch).filter(Boolean))) fetch(batch, { method: 'DELETE' }).catch(() => {})
}

const isAddress = (u) => /^https?:\/\//i.test(u)
/** The web addresses a text consists of; none when it says anything else. */
const addressesOf = (text) => {
  const words = text.split(/\s+/).filter(Boolean)
  return words.every(isAddress) ? words : []
}

/** What a drop or paste brought: files with those inside its folders, or else its web addresses. `unreadable`: some of it can't be read. */
async function brought(data) {
  const urls = data.getData('text/uri-list').split(/\s+/).filter(isAddress)
  if (!urls.length) urls.push(...addressesOf(data.getData('text/plain')))
  // the entries are gone once this event is over
  const entries = [...data.items].filter((i) => i.kind === 'file').map((i) => i.webkitGetAsEntry?.() || i.getAsFile()).filter(Boolean)
  const files = []
  let unreadable = false
  for (const e of entries) {
    if (e instanceof File) files.push({ file: e, path: [] })
    else {
      try {
        for await (const f of under(e, [])) files.push(f)
      } catch {
        unreadable = true
      }
    }
  }
  return { files, urls: files.length ? [] : urls, unreadable }
}

/** Follows what is dragged over the page from outside, told as the shell tells of it; a drop has a promise of what it `brought`. */
export function onPageDrops(tell) {
  // a picture of the page itself is dragged as a file too
  let own = false
  let over = false
  const wanted = (e) => !own && ['Files', 'text/uri-list'].some((k) => e.dataTransfer?.types.includes(k))
  const position = (e) => ({ x: e.clientX * devicePixelRatio, y: e.clientY * devicePixelRatio })
  addEventListener('dragstart', () => (own = true), true)
  addEventListener('dragend', () => (own = false), true)
  addEventListener('dragover', (e) => {
    if (!wanted(e)) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'copy'
    tell({ type: over ? 'over' : 'enter', position: position(e) })
    over = true
  })
  addEventListener('dragleave', (e) => {
    if (!over || e.relatedTarget) return
    over = false
    tell({ type: 'leave' })
  })
  addEventListener('drop', (e) => {
    if (!wanted(e)) return
    e.preventDefault()
    over = false
    tell({ type: 'drop', position: position(e), brought: brought(e.dataTransfer) })
  })
}

/** Whether the page may read the clipboard when asked to: outside a desktop's window only where the connection is encrypted, or on the same device. */
export const canReadClipboard = windowed || !!navigator.clipboard?.read

const stamp = () => {
  const d = new Date()
  const two = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}-${two(d.getMinutes())}-${two(d.getSeconds())}`
}
// a picture copied from a page or a program comes without a name of its own
const named = (f) => (f.type.startsWith('image/') && /^image\.\w+$/.test(f.name) ? new File([f], `Pasted ${stamp()}.${f.name.split('.').pop()}`, { type: f.type, lastModified: f.lastModified }) : f)

/** Follows what is pasted into the page, except into a text field, as a promise of what it brought. */
export function onPagePaste(tell) {
  addEventListener('paste', (e) => {
    if (e.target.closest?.('input, textarea, [contenteditable]')) return
    e.preventDefault()
    tell(brought(e.clipboardData).then((got) => ({ ...got, files: got.files.map((f) => ({ ...f, file: named(f.file) })) })))
  })
}

/** The clipboard's picture, files or web addresses, read when the person asks for it. */
export async function readClipboard() {
  if (windowed) {
    const { paths, picture, text } = await call('network_clipboard')
    if (paths.length) return { ...(await ownFiles(paths)), urls: [] }
    if (picture) return { files: [{ file: named(new File([await (await fetch(`data:image/png;base64,${picture}`)).blob()], 'image.png', { type: 'image/png' })), path: [] }], urls: [] }
    return { files: [], urls: addressesOf(text) }
  }
  const files = []
  let urls = []
  for (const item of await navigator.clipboard.read()) {
    const kind = item.types.find((k) => k.startsWith('image/'))
    if (kind) files.push({ file: named(new File([await item.getType(kind)], `image.${kind.slice(6)}`, { type: kind })), path: [] })
    else if (item.types.includes('text/plain')) urls = addressesOf(await (await item.getType('text/plain')).text())
  }
  return { files, urls }
}
