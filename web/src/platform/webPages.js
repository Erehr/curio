// Plugins' pages of a library on another computer: where they come from, what they ask of the library's computer (src/core/remote/pages.rs) and of this page's window, and the events they follow. webBridge.js puts these in the place of the shell's commands.

const FOLLOW_AGAIN_MS = 3000
/** Items a selection's event names at most, as src/desktop/reads.rs has it. */
const SELECTION_TOLD = 1000

/** All that the library's computer may ask of this window for a page: what the operations it lets pages use (`PAGE_OPERATIONS` in src/core/remote/pages.rs) need of one. The window can do more, such as open a folder of this computer as a library, and that is not another computer's to ask. */
const ASKED_OF_WINDOW = new Set([
  'selection.set', 'selection.menu', 'view.get', 'view.show', 'view.setSearch', 'view.setSample', 'view.setDisplay', 'view.setFilters', 'view.showWith', 'view.showItems', 'view.cards',
  'viewer.open', 'viewer.close', 'viewer.current', 'item.window', 'app.openUrl',
  'ui.notify', 'ui.confirm', 'ui.prompt', 'ui.pickTags', 'ui.pickFolders', 'ui.pickField', 'ui.pickColor', 'ui.menu',
])

export function pagesFor({ base: root, origin, connect, library, opened, addresses, uids, refused, unreachable, emit, hears, open }) {
  const under = (plugin) => `${root}/plugin/${encodeURIComponent(plugin)}`

  // where each plugin's files come from, for this device
  const bases = new Map()
  async function find(plugins) {
    for (const id of bases.keys()) if (!plugins.includes(id)) bases.delete(id)
    const wanted = plugins.filter((id) => !bases.has(id))
    if (wanted.length) for (const [id, path] of Object.entries(await addresses(wanted))) bases.set(id, origin + path)
  }
  const base = (plugin) => bases.get(plugin) ?? null

  /** The plugins with something to open here, as the shell's `plugin_list` tells of them. */
  function plugins(shown) {
    const of = (list, id) => list.filter((x) => x.plugin === id)
    const all = [...bases.keys()].map((id) => ({ id, name: shown.names[id] ?? id, icon: shown.icons[id], source: 'native', enabled: true, problem: null, windows: of(shown.windows, id), views: of(shown.views, id), widgets: of(shown.widgets, id).length, formats: [], actions: of(shown.actions, id).length }))
    return all.filter((p) => p.windows.length || p.views.length || p.actions)
  }

  // ---------------------------------------------------------------- calls

  // questions to this page's window, put as the shell puts them (app/windowRequests.js), by id; below zero, so the shell's own have others
  const waiting = new Map()
  let last = 0
  // `opened` stays out: this window shows the one library for as long as it is there, while that one is opened anew whenever Curio is started again on its computer
  async function askWindow({ op, args: { opened: _, ...args } }) {
    if (!ASKED_OF_WINDOW.has(op)) return { error: { code: 'not_allowed', message: `This window does no ${op} for another computer` } }
    if (op === 'app.openUrl') return open.address(args), { ok: {} }
    if (op === 'item.window') return await open.items(args), { ok: {} }
    if (!hears('api-window')) return { error: { code: 'no_window', message: 'This window answers no questions' } }
    return new Promise((ok) => {
      waiting.set(--last, ok)
      emit('api-window', { id: last, op, args, to: 'main' })
    })
  }

  // what is selected on this page, which the computer doesn't know
  let selection = []
  // files that calls were answered with, until they are taken
  const files = new Map()

  /** One call of a page. What it asks of the window is done here, and the call made again with the answer. */
  async function call(plugin, op, args) {
    const answers = []
    for (;;) {
      const init = { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Curio-Opened': opened() }, body: JSON.stringify({ op, args, base: base(plugin), selection, answers }) }
      const r = await fetch(`${under(plugin)}/call`, init).catch(() => null)
      if (!r) return { error: unreachable() }
      if (r.ok && r.headers.has('X-Curio-File')) {
        const key = String(--last)
        files.set(key, r)
        return { file: { key, type: r.headers.get('Content-Type') } }
      }
      const got = await r.json().catch(() => ({ code: 'failed', message: `${r.status} ${r.statusText}` }))
      if (!r.ok) {
        refused(got.code)
        return { error: { code: got.code, message: got.message } }
      }
      if (!got.ask) return got
      answers.push(await askWindow(got.ask))
    }
  }

  // ---------------------------------------------------------------- events

  // by subscription: the events asked for and the connection they come on
  const followers = new Map()

  function follow(sub, plugin, filter) {
    return new Promise((answer) => {
      const f = { names: filter.events, connection: null, retry: null, after: filter.after }
      followers.set(sub, f)
      const begin = () => {
        const told = (e) => {
          // said again every so often, to show that the computer is there
          if (e.ready) {
            f.after ??= e.from
            return answer({ ok: {} })
          }
          if (!e.error) {
            f.after = e.id
            return emit('plugin-event', { sub, to: 'main', event: e })
          }
          followers.delete(sub)
          answer(e)
        }
        // tried again for as long as the page is there, from where it was; a first try that failed may have missed anything
        const ended = () => {
          f.after ??= '0'
          if (followers.get(sub) === f) f.retry = setTimeout(begin, FOLLOW_AGAIN_MS)
        }
        f.connection = connect(`${under(plugin)}/events?filter=${encodeURIComponent(JSON.stringify({ ...filter, after: f.after }))}`, told, ended)
      }
      begin()
    })
  }
  function unfollow(sub) {
    const f = followers.get(sub)
    followers.delete(sub)
    clearTimeout(f?.retry)
    f?.connection?.close()
  }

  /** Tells the pages that follow it of something this window did, which the computer has no part in. */
  async function tell(name, data) {
    const subs = [...followers].filter(([, f]) => f.names.includes(name) || f.names.includes(`${name.split('.')[0]}.*`))
    if (!subs.length) return
    const event = { id: null, name, library, at: Date.now(), data: { window: 'main', ...(await data()) } }
    for (const [sub, f] of subs) if (followers.get(sub) === f) emit('plugin-event', { sub, to: 'main', event })
  }
  let viewed = null
  function shown(what, value) {
    if (what === 'view') return tell('view.changed', () => value)
    const before = viewed
    viewed = value.id == null ? null : value
    if (viewed) tell('viewer.opened', async () => {
      const [id] = await uids([value.id])
      return { id, file: value.file == null ? id : (await uids([value.file]))[0] }
    })
    else if (before) tell('viewer.closed', async () => ({ id: (await uids([before.id]))[0] }))
  }

  const commands = {
    plugin_api: ({ plugin, op, args }) => call(plugin, op, args),
    plugin_file: ({ key }) => {
      const r = files.get(key)
      files.delete(key)
      return r.arrayBuffer()
    },
    api_window_reply: ({ id, ok, error }) => {
      waiting.get(id)?.(error ? { error } : { ok: ok ?? {} })
      waiting.delete(id)
    },
    plugin_subscribe: ({ plugin, sub, filter }) => follow(sub, plugin, filter),
    plugin_unsubscribe: ({ sub }) => void (sub == null ? [...followers.keys()].forEach(unfollow) : unfollow(sub)),
    set_selection: ({ ids }) => {
      selection = ids
      tell('selection.changed', async () => ({ count: ids.length, ids: await uids(ids.slice(0, SELECTION_TOLD)) }))
    },
    window_shown: ({ what, value }) => void shown(what, value),
  }
  return { find, base, plugins, commands }
}
