# item (Lifecycle)

Operations for duplicating items, transferring items across libraries, exporting files to disk and moving items through Trash, Restore and Purge.

## item.duplicate {#item-duplicate}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/duplicate</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_duplicate</span>
</div>

Create independent duplicate items with their own copied file bytes and identical tags, folders, ratings, notes, source URLs and custom fields.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Item IDs to duplicate. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** `{ success: true; ids: string[] }` — UUIDs of the new duplicate items.

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/duplicate \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."]}'
    ```

=== "JavaScript"

    ```javascript
    const { ids } = await curio.item.duplicate({ ids: [item.id] })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"item_duplicate","arguments":{"ids":["0194b7a2-..."]}}}
    ```

**Example response**

```json
{ "success": true, "ids": ["0194b7d0-1111-7222-8333-444455556666"] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added) (`how: "duplicate"`).

---

## item.copyToLibrary {#item-copytolibrary}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/copyToLibrary</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_copyToLibrary</span>
</div>

Copy items (and their grouped companions, tags, ratings, notes, matching custom fields, bookmarks, reading positions and saved model views) into another open or closed library. The caller must also be permitted to access the destination library.

!!! note "Network libraries"
    `to` also takes a network library in this computer's list, which [`library.list`](libraries.md#library-list) lists with `network: true`; a caller limited to certain libraries needs its ID among them. The answer comes when everything has arrived. If nothing gets through for a minute, the call fails with `503 busy` and the transfer goes on by itself, so don't repeat it. The source is always a library of this computer.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Source item IDs. |
| `to` *(required)* | `string` | Destination library ID from [`library.list`](libraries.md#library-list), folder path or name. For a [network library](../../features/libraries/sharing.md#open-a-library-of-another-computer), its ID or name. |
| `library` | `string` | Source library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** `{ success: boolean; count: number; kept: KeptItem[] }`. `count` is how many items were copied. `kept` lists the ones that stayed only in the source library, and `success` is `true` when it is empty:

| `kept` property | Type | Description |
|---|---|---|
| `id`, `name` | `string` | The item. |
| `reason` | `string` | `exists`: the destination already indexes the file and its notes, rating, URL or manual values differ, or it belongs to another item there. `failed`: see `error`. |
| `fields` | `string[]` | With `fields`: keys of the values that have no place in the destination. |
| `error` | `string` | With `failed`: what went wrong. |

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/copyToLibrary \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."],"to":"Archive"}'
    ```

=== "JavaScript"

    ```javascript
    const { count } = await curio.item.copyToLibrary({ ids: [item.id], to: 'Archive' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"item_copyToLibrary","arguments":{"ids":["0194b7a2-..."],"to":"Archive"}}}
    ```

**Example response**

```json
{ "success": true, "count": 1, "kept": [] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added) on the destination library. Returns `404 unknown_library` or `409 library_offline` if destination cannot be reached; `403 not_allowed` if token cannot reach `to`.

---

## item.moveToLibrary {#item-movetolibrary}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/moveToLibrary</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_moveToLibrary</span>
</div>

Copy items to another library with fsync and BLAKE3 byte verification, then remove them from the source library (without leaving them in the source library's Trash; managed copies go to the OS Recycle Bin and linked files on disk are left untouched). An item leaves the source only when the destination has all of it and it hasn't changed since it was read. Data that third-party plugins keep for an item is not transferred. A network library as `to` works as in [`item.copyToLibrary`](#item-copytolibrary).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Source item IDs. |
| `to` *(required)* | `string` | Destination library ID from [`library.list`](libraries.md#library-list), folder path or name. For a [network library](../../features/libraries/sharing.md#open-a-library-of-another-computer), its ID or name. |
| `dropFields` | `string[]` | Keys of fields whose values may be lost where the destination can't hold them. Items with other such values stay. Pass the `fields` of the items in `kept` after asking. |
| `library` | `string` | Source library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** `{ success: boolean; count: number; kept: KeptItem[] }`. `count` is how many items moved. `kept` lists the ones that stayed only in the source library, and `success` is `true` when it is empty:

| `kept` property | Type | Description |
|---|---|---|
| `id`, `name` | `string` | The item. |
| `reason` | `string` | `fields`: a value set by hand has no enabled field of that key in the destination, or its type can't hold it; nothing was copied. `changed`: the item, its group or a chosen thumbnail changed after it was read, so the destination has the earlier version and the source keeps the current one. `exists`: the destination already indexes the file and its notes, rating, URL or manual values differ, or it belongs to another item there. `failed`: see `error`. |
| `fields` | `string[]` | With `fields`: keys of the values that have no place in the destination. |
| `error` | `string` | With `failed`: what went wrong. |

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/moveToLibrary \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."],"to":"Archive"}'
    ```

=== "JavaScript"

    ```javascript
    const { count, kept } = await curio.item.moveToLibrary({ ids: [item.id], to: 'Archive' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"item_moveToLibrary","arguments":{"ids":["0194b7a2-..."],"to":"Archive"}}}
    ```

**Example response**

```json
{ "success": true, "count": 1, "kept": [] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added) on destination and [`items.removed`](../events/items.md#items-removed) (`purged: true`) on source.

---

## item.export {#item-export}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/export</span>
  <span class="curio-badge">Permission: files.outside</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_export</span>
</div>

Copy items' files into a folder on disk (creating the folder if missing and appending numeric suffixes rather than overwriting existing files).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Item IDs to export. |
| `folder` *(required)* | `string` | Destination directory path on disk. |
| `members` | `boolean` | Also export companion/grouped member files. Default: `true`. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** `{ success: true; count: number }`.

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/export \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."],"folder":"C:\\Exports\\Selected","members":true}'
    ```

=== "JavaScript"

    ```javascript
    const { count } = await curio.item.export({ ids: [item.id], folder: 'C:\\Exports\\Selected' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"item_export","arguments":{"ids":["0194b7a2-..."],"folder":"C:\\Exports\\Selected"}}}
    ```

**Example response**

```json
{ "success": true, "count": 1 }
```

**Events and errors** Read-only in the database; writes only to `folder`. Returns `403 not_allowed` without `files.outside`.

---

## item.trash {#item-trash}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/trash</span>
  <span class="curio-badge">Permission: metadata.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_trash</span>
</div>

Move items to the library Trash. Original files remain intact until [`item.purge`](#item-purge) empties the Trash.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Item IDs to trash. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/trash \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."]}'
    ```

=== "JavaScript"

    ```javascript
    await curio.item.trash({ ids: [item.id] })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"item_trash","arguments":{"ids":["0194b7a2-..."]}}}
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits [`items.removed`](../events/items.md#items-removed) (`purged: false`).

---

## item.restore {#item-restore}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/restore</span>
  <span class="curio-badge">Permission: metadata.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_restore</span>
</div>

Restore trashed items back to the library and their previous folders.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Trashed item IDs to restore. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/restore \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."]}'
    ```

=== "JavaScript"

    ```javascript
    await curio.item.restore({ ids: [item.id] })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"item_restore","arguments":{"ids":["0194b7a2-..."]}}}
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added) (`how: "restore"`).

---

## item.purge {#item-purge}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/purge</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_purge</span>
</div>

Permanently remove trashed items from the library (or empty the entire Trash). Managed copies owned by Curio are sent to the system trash / Recycle Bin; linked location originals on disk are never deleted.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` | `(string \| number)[]` | *Unless `all: true`.* Specific trashed item IDs to purge. |
| `all` | `boolean` | Empty the entire Trash. Default: `false`. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/purge \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"ids":["0194b7a2-..."]}'
    ```

=== "JavaScript"

    ```javascript
    await curio.item.purge({ ids: [item.id] })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"item_purge","arguments":{"all":true}}}
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Emits [`items.removed`](../events/items.md#items-removed) (`purged: true`).
