# State

Curio provides six storage scopes for plugins, all isolated to the plugin's ID and covered by implicit `library.read` with no extra permissions.

| Storage API | Scope & limit | Visibility & persistence |
|---|---|---|
| [`plugin.state`](../../api/operations/plugin.md#plugin-state-set) | Per library, per key (`1 MB` / key) | Private JSON; no `items.changed` event; stored in `library.db` (survives library move) |
| [`plugin.itemState`](../../api/operations/plugin.md#plugin-itemstate-set) | Per library, per item (`64 KB` / item) | Private JSON; no `items.changed` event; stored in `library.db` (deleted with item) |
| [`plugin.cache`](../../api/operations/plugin.md#plugin-cache-set) | Per library, files (`32 MB` / file) | Private files in the library's cache folder; not in `library.db` or its backups; deleted with the plugin |
| [`plugin.data`](../../api/operations/plugin.md#plugin-data-set) | Per computer across all libraries, files (`256 MB` / file) | Private files in `plugin-data/<plugin id>/` in Curio's app data directory; not in backups; deleted with the plugin |
| [`plugin.settings`](../../api/operations/plugin.md#plugin-settings-set) | Per computer across all libraries (config JSON) | Shown via the `settings` page; fires `plugin.settingsChanged`; machine config (not in library) |
| [`fields[]`](../contributions/fields.md) | Per library, per item (typed EAV) | **Visible and searchable** (Inspector, Search, Filter, Sort, Export); triggers `items.changed`; stored in `library.db` |

## plugin.state

Use `plugin.state.get({ key })` and `plugin.state.set({ key, value })` for library-specific configuration, saved presets, caches or last viewport state (up to **1 MB** per key):

```javascript
const { value } = await curio.plugin.state.get({ key: 'presets' })
const presets = value || []
presets.push({ name: 'WebP 85', quality: 0.85 })
await curio.plugin.state.set({ key: 'presets', value: presets })
```

## plugin.itemState

Use `plugin.itemState.get({ id })`, `plugin.itemState.getMany({ ids })` and `plugin.itemState.set({ id, value })` for high-frequency or opaque per-item state (up to **64 KB** per item), such as reading positions, scroll offsets, 3D camera angles or crop rectangles:

```javascript
// Batch-read progress across a whole series widget in one call
const progressMap = await curio.plugin.itemState.getMany({ ids: seriesIds })

// Save reading position every few seconds without refreshing Curio's main grid
await curio.plugin.itemState.set({ id: bookId, value: { cfi: currentCfi, zoom: 1.1 } })
```

When an item is permanently deleted, Curio deletes its `plugin.itemState` rows with it.

## plugin.cache

Use `plugin.cache.list()`, `plugin.cache.get({ name })`, `plugin.cache.set({ name, data })` and `plugin.cache.clear()` for files the plugin can make again, such as an index or converted pictures:

```javascript
const files = await curio.plugin.cache.list()
const blob = files.some((f) => f.name === 'index.bin') ? await curio.plugin.cache.get({ name: 'index.bin' }) : null
```

`data` is base64 or a `data:` address. The files sit beside the library's thumbnails, so they move with the library, stay out of backups and don't make `library.db` larger. Split large data over several files, so that a change writes only one of them.

## plugin.data

Use `plugin.data.list()`, `plugin.data.get({ name })`, `plugin.data.set({ name, data })` and `plugin.data.clear()` for files that belong to the computer rather than to a library, such as a downloaded model or a program's working files. Send files from 32 MB to 256 MB with [`plugin.data.writeUrl`](../../api/operations/plugin.md#plugin-data-writeurl), and larger ones as several files:

```javascript
const { url } = await curio.plugin.data.writeUrl({ name: 'v2/model.bin' })
await fetch(url, { method: 'PUT', body: blob })
```

Read them back with [`plugin.data.fileUrl`](../../api/operations/plugin.md#plugin-data-fileurl), whole or in parts.

The files are in `plugin-data/<plugin id>/` in Curio's app data directory (`%APPDATA%\Curio` on Windows, `~/.local/share/Curio` on Linux, `~/Library/Application Support/Curio` on macOS, `Curio data/` in portable mode), where the plugin's [programs](../programs/runtime.md#environment) read and write them directly. [`plugin.data.reveal`](../../api/operations/plugin.md#plugin-data-reveal) opens the folder in the file manager for files people add themselves, such as their own models. Those can be read under whatever names `plugin.data.list` gives. `tools` in it holds the programs of [`tool.download`](../../api/operations/tool.md#tool-download), and `plugin.data` writes nothing there.

## plugin.settings

Use `plugin.settings.get()` and `plugin.settings.set({ values })` for user preferences shared across every library on the same computer (such as Reader typography defaults, 3D viewer shading defaults or converter presets):

```javascript
const prefs = await curio.plugin.settings.get()
await curio.plugin.settings.set({ values: { fontSize: 18, theme: 'sepia' } })
```

Calling `plugin.settings.set` notifies every other open page of the plugin across all windows (including **Settings › Plugins**) via [`plugin.settingsChanged`](../hooks/lifecycle.md#plugin-settingschanged).

A page on [another device](runtime.md#other-devices) neither reads nor sets what is typed into an option of the plugin's [downloader](../contributions/downloaders.md), such as an API key.

## Fields vs state

- **Store in `fields[]`**: Values the user may search, filter, sort, group by, inspect in columns or export (such as `read_state: "finished"`, `read_progress: 100`, `model_triangles`, `author` or `prompt`).
- **Store in `plugin.itemState`**: Internal UI state that should not clutter the Inspector or trigger search index updates (such as scroll offsets, EPUB CFI strings, 3D camera quaternions or collapsed panel flags).

## Limits & events

- **Deleting keys**: Pass `null` as `value` in `plugin.state.set` or `plugin.itemState.set`, or for any key in `plugin.settings.set({ values: { oldKey: null } })`, to delete that key. `null` as `data` deletes a file of `plugin.cache` or `plugin.data`.
- **Size errors**: Exceeding **1 MB** (`plugin.state`) or **64 KB** (`plugin.itemState`) rejects with `400 bad_request`, as does a file over **32 MB** (`plugin.cache.set`, `plugin.data.set`).

## Logs & storage

- **Logs**: Write diagnostic lines to `curio.log` with [`plugin.log({ level, message })`](../../api/operations/plugin.md#plugin-log).
- **WebView storage**: `localStorage` and IndexedDB work inside the plugin's isolated origin, except in a browser on [another device](runtime.md#other-devices), but treat them as disposable caches because WebView storage can be cleared independently of library backups.
