# plugin

Plugin-exclusive operations for storing private library-scoped JSON state, per-item private state, files in the library's cache, computer-scoped plugin settings, structured logging and closing plugin windows or popovers. Every operation requires only the plugin's implicit `library.read` permission and is isolated to the calling plugin's own ID. None of these operations are exposed to external web tokens or MCP.

## plugin.state.get {#plugin-state-get}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Read a private JSON value stored by this plugin for the current library under `key` (`null` if unset).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `key` *(required)* | `string` | Storage key within this plugin's namespace. |

**Returns** `{ value: unknown }`.

**Example request**

=== "Plugin page"

    ```javascript
    const { value } = await curio.plugin.state.get({ key: 'lastPreset' })
    ```

**Example response**

```json
{ "value": { "format": "webp", "quality": 88 } }
```

**Events and errors** Read-only. Returns `403 not_allowed` outside a plugin caller.

---

## plugin.state.set {#plugin-state-set}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Store any JSON value (up to **1 MiB**) for this plugin in the current library. Pass `value: null` to delete the key.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `key` *(required)* | `string` | Storage key (1–200 characters). |
| `value` *(required)* | `unknown` | Any JSON-serializable value (≤ 1 MiB), or `null` to delete. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.state.set({ key: 'lastPreset', value: { format: 'webp', quality: 88 } })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no library events. Returns `400 bad_request` if `key` is empty or exceeds 200 characters, or serialized JSON exceeds 1 MiB; `403 not_allowed` outside a plugin caller.

---

## plugin.itemState.get {#plugin-itemstate-get}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Read private data stored by this plugin for one item (such as a Reader page position or bookmarks); returns `{ value: null }` when none exists.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `id` *(required)* | `string \| number` | Item UUID or row ID. |

**Returns** `{ value: unknown }`.

**Example request**

=== "Plugin page"

    ```javascript
    const { value } = await curio.plugin.itemState.get({ id: item.id })
    ```

**Example response**

```json
{ "value": { "page": 14, "bookmarks": [{ "page": 3, "name": "Map" }] } }
```

**Events and errors** Read-only. Returns `403 not_allowed` outside a plugin caller, or `404 not_found` if `id` does not exist.

---

## plugin.itemState.getMany {#plugin-itemstate-getmany}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Batch-read private plugin item state for multiple items at once. Items with no saved state are omitted from the returned object.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Item IDs to read. |

**Returns** `Record<string, unknown>` (keyed by item UUID).

**Example request**

=== "Plugin page"

    ```javascript
    const states = await curio.plugin.itemState.getMany({ ids: [book1, book2] })
    ```

**Example response**

```json
{ "0194b7a2-...": { "page": 14 } }
```

**Events and errors** Read-only. Returns `403 not_allowed` outside a plugin caller, or `404 not_found` if any ID in `ids` does not exist.

---

## plugin.itemState.set {#plugin-itemstate-set}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Store private JSON data (up to **64 KiB**) attached to an item, automatically deleted if the item is purged. Pass `value: null` to remove it. Emits **no** `items.changed` event, so saving scroll or reading progress frequently never causes UI redraws.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `id` *(required)* | `string \| number` | Item UUID or row ID. |
| `value` *(required)* | `unknown` | JSON value (≤ 64 KiB), or `null` to delete. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.itemState.set({ id: item.id, value: { page: 15 } })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `400 bad_request` if payload exceeds 64 KiB, `403 not_allowed` outside a plugin caller or `404 not_found` if `id` does not exist.

---

## plugin.cache.list {#plugin-cache-list}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

List the files this plugin keeps in the library's cache.

**Returns** `{ name: string; size: number }[]`, sizes in bytes.

**Example request**

=== "Plugin page"

    ```javascript
    const files = await curio.plugin.cache.list()
    ```

**Example response**

```json
[{ "name": "index.bin", "size": 541204 }]
```

**Events and errors** Read-only. Returns `403 not_allowed` outside a plugin caller.

---

## plugin.cache.get {#plugin-cache-get}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Read a file this plugin keeps in the library's cache.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name: 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end. |

**Returns** the bytes as a `Blob`.

**Example request**

=== "Plugin page"

    ```javascript
    const blob = await curio.plugin.cache.get({ name: 'index.bin' })
    ```

**Events and errors** Read-only. Returns `404 not_found` if no file has that name, `400 bad_request` for an invalid name or `403 not_allowed` outside a plugin caller.

---

## plugin.cache.set {#plugin-cache-set}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Keep a file (up to **32 MB**) in the library's cache, replacing one of the same name. Use it for data the plugin can make again: the cache moves with the library but isn't part of backups, and the files are deleted when the plugin is removed. A reader never sees a half-written file.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name: 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end. |
| `data` *(required)* | `string \| null` | The file as base64 or a `data:` address, or `null` to delete it. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    const data = await new Promise((resolve) => {
          const reader = new FileReader()
          reader.onload = () => resolve(reader.result)
          reader.readAsDataURL(blob)
        })
        await curio.plugin.cache.set({ name: 'index.bin', data })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `400 bad_request` for an invalid name, data that isn't base64 or a file over 32 MB, `422 failed` if it can't be written or `403 not_allowed` outside a plugin caller.

---

## plugin.cache.clear {#plugin-cache-clear}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Delete every file this plugin keeps in the library's cache.

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.cache.clear()
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `422 failed` if a file can't be deleted or `403 not_allowed` outside a plugin caller.

---

## plugin.data.list {#plugin-data-list}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

List the files this plugin keeps on this computer for every library, including those its programs wrote to `CURIO_PLUGIN_DATA`. Names starting with a dot are left out.

**Returns** `{ name: string; size: number }[]`, sizes in bytes.

**Example request**

=== "Plugin page"

    ```javascript
    const files = await curio.plugin.data.list()
    ```

**Example response**

```json
[{ "name": "v2/model.bin", "size": 181403648 }]
```

**Events and errors** Read-only. Returns `403 not_allowed` outside a plugin caller.

---

## plugin.data.get {#plugin-data-get}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Read a file this plugin keeps on this computer. A page can read files up to 512 MB.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name, with folders if wanted (`v2/model.bin`): up to 5 parts, each 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end. |

**Returns** the bytes as a `Blob`.

**Example request**

=== "Plugin page"

    ```javascript
    const blob = await curio.plugin.data.get({ name: 'v2/model.bin' })
    ```

**Events and errors** Read-only. Returns `404 not_found` if no file has that name, `400 bad_request` for an invalid name or `403 not_allowed` outside a plugin caller.

---

## plugin.data.set {#plugin-data-set}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Keep a file (up to **32 MB**) on this computer, replacing one of the same name. It is the same for every library, isn't part of backups and is deleted when the plugin is removed. A reader never sees a half-written file. For files up to 256 MB use [`plugin.data.writeUrl`](#plugin-data-writeurl).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name, with folders if wanted (`v2/model.bin`): up to 5 parts, each 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end. |
| `data` *(required)* | `string \| null` | The file as base64 or a `data:` address, or `null` to delete it. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.data.set({ name: 'session.json', data: btoa(JSON.stringify(session)) })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `400 bad_request` for an invalid name, data that isn't base64 or a file over 32 MB, `422 failed` if it can't be written or `403 not_allowed` outside a plugin caller.

---

## plugin.data.writeUrl {#plugin-data-writeurl}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page bridge</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages only</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Create a single-use URL that a plugin page can `PUT` a file to, to be kept as [`plugin.data.set`](#plugin-data-set) does but without base64 and for files up to **256 MB**. The URL expires 10 minutes after it is made, so ask for it just before sending.

!!! warning "Send larger files in parts"
    On Windows, a single `PUT` of about 500 MB or more ends the web view and with it every Curio window. Keep a larger file as several files, such as `v2/model.bin.000` and `v2/model.bin.001`, and join them after reading.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name, with folders if wanted (`v2/model.bin`): up to 5 parts, each 1 to 100 letters, digits, `.`, `-` and `_`, without a dot at either end. |

**Returns** `{ url: string }`. The `PUT` answers `{ ok: { success: true } }`, or `{ error }` with a matching status.

**Example request**

=== "Plugin page"

    ```javascript
    const model = await (await fetch('https://example.com/model.bin')).blob()
    const { url } = await curio.plugin.data.writeUrl({ name: 'v2/model.bin' })
    const res = await fetch(url, { method: 'PUT', body: model })
    if (!res.ok) throw new Error((await res.json()).error.message)
    ```

**Events and errors** Emits no events. Returns `400 bad_request` for an invalid name or `403 not_allowed` outside plugin pages. The `PUT` returns `404 not_found` if the URL was used or has expired.

---

## plugin.data.fileUrl {#plugin-data-fileurl}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page bridge</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages only</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Return an address a plugin page reads a kept file from, whole or in parts with a `Range` header. For files too large for [`plugin.data.get`](#plugin-data-get) and for formats read a part at a time, such as map archives. The address works until the library is closed.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | File name given to [`plugin.data.set`](#plugin-data-set) or [`plugin.data.writeUrl`](#plugin-data-writeurl). |

**Returns** `{ url: string }`.

**Example request**

=== "Plugin page"

    ```javascript
    const { url } = await curio.plugin.data.fileUrl({ name: 'v2/model.bin' })
    const head = await (await fetch(url, { headers: { range: 'bytes=0-1023' } })).arrayBuffer()
    ```

**Events and errors** Emits no events. Returns `404 not_found` if nothing is kept under the name or `403 not_allowed` outside plugin pages.

---

## plugin.data.reveal {#plugin-data-reveal}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Open the plugin's folder in the operating system's file manager, so that files can be put there by hand, such as models for a plugin that runs them. Curio makes the folder when there is none. [`plugin.data.list`](#plugin-data-list) then lists the files under whatever names they have.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `folder` | `string` | A folder in it, named by the rules of [`plugin.data.set`](#plugin-data-set). Defaults to the plugin's own folder. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.data.reveal({ folder: 'models' })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `400 bad_request` for a folder name that isn't allowed or `403 not_allowed` without `ui`. Not available on another device or on `curio-server`.

---

## plugin.data.clear {#plugin-data-clear}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Delete every file this plugin keeps on this computer, including those its programs wrote.

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.data.clear()
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits no events. Returns `422 failed` if a file can't be deleted or `403 not_allowed` outside a plugin caller.

---

## plugin.settings.get {#plugin-settings-get}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Read the plugin's computer-wide settings (shared across all libraries on this machine).

**Parameters** None (`{}`).

**Returns** `Record<string, unknown>`.

**Example request**

=== "Plugin page"

    ```javascript
    const settings = await curio.plugin.settings.get()
    ```

**Example response**

```json
{ "theme": "sepia", "fontSize": 18, "trackProgress": true }
```

**Events and errors** Read-only. A page on [another device](../../plugins/pages/runtime.md#other-devices) gets no typed options, such as API keys. Returns `403 not_allowed` outside a plugin caller.

---

## plugin.settings.set {#plugin-settings-set}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (per computer)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Merge key-value updates into the plugin's computer-wide settings (up to **1 MiB** total; `null` deletes a key). All other pages of this plugin across open Curio windows receive [`plugin.settingsChanged`](../../plugins/hooks/lifecycle.md#plugin-settingschanged).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `values` *(required)* | `Record<string, unknown>` | Keys to set or clear (`null`). |

**Returns** `Record<string, unknown>` — the full merged settings object.

**Example request**

=== "Plugin page"

    ```javascript
    const updated = await curio.plugin.settings.set({ values: { fontSize: 20, oldKey: null } })
    ```

**Example response**

```json
{ "theme": "sepia", "fontSize": 20, "trackProgress": true }
```

**Events and errors** Delivers [`plugin.settingsChanged`](../../plugins/hooks/lifecycle.md#plugin-settingschanged) to sibling pages of the plugin. Returns `400 bad_request` if total settings exceed 1 MiB, `403 not_allowed` outside a plugin caller and for a typed option from a page on [another device](../../plugins/pages/runtime.md#other-devices), or `422 failed` if the settings file cannot be written.

---

## plugin.log {#plugin-log}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Append a line tagged with this plugin's ID to Curio's diagnostic log (`curio.log`).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `message` *(required)* | `string` | Log line text. |
| `level` | `string` | `info`, `warn` or `error`. Default: `"info"`. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.log({ level: 'warn', message: 'Fallback parser used for legacy header' })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Writes to `curio.log`. Returns `403 not_allowed` outside a plugin caller.

---

## plugin.close {#plugin-close}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page bridge</span>
  <span class="curio-badge">Permission: library.read</span>
  <span class="curio-badge curio-badge--muted">Target: App (host window)</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin window or popover pages only</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Close the standalone plugin window hosting this page, or close a popover opened via [`ui.popover`](ui.md#ui-popover) and resolve the caller's promise with `result`.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `result` | `unknown` | Value returned to the `ui.popover` caller when closing a popover. Default: `null`. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.plugin.close({ result: { picked: 'option-b' } })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Returns `403 not_allowed` if called from a widget, view or viewer page.
