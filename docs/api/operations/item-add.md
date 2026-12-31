# item.add

Operations for importing local files and directories, downloading remote URLs, uploading raw bytes, saving web bookmarks and adding converted/edited copies beside existing items. All operations target a **library**, require `files.write` and support optional `requestId` idempotency (10-minute deduplication window).

## item.add.fromPaths {#item-add-frompaths}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/add/fromPaths</span>
  <span class="curio-badge">Permission: files.write (+ files.outside unless plugin run folder)</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_add_fromPaths</span>
</div>

Import files or directories from the local computer. Files outside existing locations are copied into managed storage (`files/`); directories are added as in-place locations unless `copy: true` copies them into managed folders. Files created inside a plugin's own `CURIO_RUN_FOLDER` do not require `files.outside`.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `paths` *(required)* | `string[]` | Non-empty list of absolute file or folder paths on disk. |
| `copy` | `boolean` | Copy directories into managed storage as library folders instead of adding them as locations. Default: `false`. |
| `move` | `boolean` | Move files or directories into managed storage instead of copying; empty source directories are removed. Default: `false`. |
| `onClash` | `string` | Filename collision policy in destination folder: `keep` (number suffix), `replace` or `skip`. Default: `"keep"`. |
| `skipIdentical` | `boolean` | Skip files whose name and content match an item in the destination folder, even with `onClash` `keep` or `replace`. Default: `false`. |
| `wait` | `boolean` | Wait up to 120 s and return created `ids` instead of returning `{ queued: true }` immediately. Moving files alone always waits, and returns an error for each file that couldn't be moved. Default: `false`. |
| `folders` | `number[]` | Library folder IDs to place new items in (first folder determines managed disk location). Default: `[]`. |
| `tags` | `string[]` | Tag names to assign (created automatically if missing). Default: `[]`. |
| `annotation` | `string` | Notes for the new items. |
| `sourceUrl` | `string` | Source URL recorded on new items. |
| `rating` | `number` | Star rating `0`–`5`. |
| `favorite` | `boolean` | Mark the new items as favorites. |
| `explicit` | `boolean` | Mark the new items as explicit. |
| `fields` | `Record<string, unknown>` | Custom field values by key. |
| `requestId` | `string` | Idempotency token (max 128 chars, 10-minute window). |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** `{ success: true; queued: true; skippedFields?: string[] } | { success: true; ids: string[]; errors?: string[]; skippedFields?: string[] }` (with optional `repeat: true`). `queued` means the import is still running. A file that can't be read is left out and the rest still come in: `ids` lists what did, and `errors` the first 100 files that didn't with the reason for each. The import stops early only when the library itself can't take more, such as on a full drive. Adding a directory that is already a location to a folder places all of its items and answers all their ids; `tags`, `fields` and the other details go to the new ones only. `skippedFields` names the `fields` left out because they aren't indexed.

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/add/fromPaths \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"paths":["C:\\Imports\\concept.png"],"folders":[3],"tags":["concept"],"wait":true}'
    ```

=== "JavaScript"

    ```javascript
    const res = await curio.item.add.fromPaths({
      paths: ['C:\\Imports\\concept.png'],
      folders: [3],
      tags: ['concept'],
      wait: true,
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"item_add_fromPaths","arguments":{"paths":["C:\\Imports\\concept.png"],"tags":["concept"],"wait":true}}}
    ```

**Example response**

```json
{ "success": true, "ids": ["0194b7c0-1a2b-7c3d-8e4f-5a6b7c8d9e0f"] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added) (with `requestId` if supplied). Returns `400 bad_request`, with nothing added, for empty `paths`, unknown `onClash`, or a `fields` value whose field is unknown or doesn't accept it; `failed` when nothing came in, or when the items did but couldn't be given their details (a repeat with the same `requestId` then answers `success: false` with their `ids`); `403 not_allowed` without `files.outside` for external paths; `404 not_found` for unknown folder IDs.

---

## item.add.fromUrls {#item-add-fromurls}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/add/fromUrls</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_add_fromUrls</span>
</div>

Download remote images or files into managed storage, or save web pages as `.url` links. Curio only downloads from the public internet (refusing loopback and private network addresses) and dispatches matching enabled plugin URL handlers first unless `handlers: false`. To save a single web address directly as a bookmark without URL handler dispatch or duplicate checks, see [`item.add.bookmark`](#item-add-bookmark).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `urls` *(required)* | `string[]` | Public `http://` or `https://` URLs. |
| `name` | `string` | Explicit display name (when passing a single URL). Default: Derived from URL/response. |
| `as` | `string` | `auto` (download files, save pages as links), `file` (always download) or `link` (always save bookmark). Default: `"auto"`. |
| `alternates` | `string[]` | Higher-resolution/alternate URLs tried in order before `urls[0]` (single-URL calls only). Default: `[]`. |
| `thumbnail` | `string` | Custom thumbnail as base64 or a `data:` picture, scaled to a thumbnail and stored as the item is created (single-URL calls only; skips background link preview fetching). |
| `referer` | `string` | `Referer` header (`http`/`https` only). |
| `userAgent` | `string` | Custom `User-Agent` header. Default: Curio default. |
| `cookies` | `string` | Per-request `Cookie` header sent strictly to the URL's own host (stripped on cross-host redirects, never stored; disallowed for plugins). |
| `cookieJar` | `object[]` | Structured cookies (`domain`, `path`, `secure`, `expires`, `name`, `value`; up to 250 entries, 64 KB) for downloader plugins, kept in memory only; disallowed for plugins. |
| `handlers` | `boolean` | Allow matching downloader plugins (with `as: "auto"`) and URL handlers to claim matching URLs (`false` bypasses them). Default: `true`. |
| `downloader` | `string` | Downloader to use for every URL, as `"<plugin>/<id>"`. |
| `probe` | `boolean` | Fetch titles, thumbnails and sizes only, leaving each item paused in the Downloads window. Default: `false`. |
| `onDuplicate` | `string` | Byte/URL duplicate policy: `keep`, `skip` or `tell` (returns `duplicates` list). Default: `"keep"`. |
| `wait` | `boolean` | Wait up to 60 s for results (`false`, a downloader plugin or `probe` queues immediately and returns `{ queued: true }`). Default: `true`. |
| `folders` | `number[]` | Library folder IDs to place new items in (first folder determines managed disk location). Default: `[]`. |
| `tags` | `string[]` | Tag names to assign (created automatically if missing). Default: `[]`. |
| `annotation` | `string` | Notes for the new items. |
| `sourceUrl` | `string` | Source URL recorded on new items (overrides the downloaded URL when set). |
| `rating` | `number` | Star rating `0`–`5`. |
| `favorite` | `boolean` | Mark the new items as favorites. |
| `explicit` | `boolean` | Mark the new items as explicit. |
| `fields` | `Record<string, unknown>` | Custom field values by key. |
| `requestId` | `string` | Idempotency token (max 128 chars, 10-minute window). |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Added`](../types/item.md#added).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/add/fromUrls \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"urls":["https://example.com/art.png"],"name":"Sunset Study","tags":["web"],"onDuplicate":"skip","wait":true}'
    ```

=== "JavaScript"

    ```javascript
    const added = await curio.item.add.fromUrls({
      urls: ['https://example.com/art.png'],
      name: 'Sunset Study',
      tags: ['web'],
      onDuplicate: 'skip',
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"item_add_fromUrls","arguments":{"urls":["https://example.com/art.png"],"tags":["web"]}}}
    ```

**Example response**

```json
{
  "success": true,
  "ids": ["0194b7c1-2b3c-7d4e-9f0a-1b2c3d4e5f60"],
  "errors": []
}
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added). Individual download failures appear in `errors[]` rather than aborting the whole batch. URLs that aren't taken at all are also listed in `refused[]`, even when the call answers `queued: true`.

---

## item.add.fromBytes {#item-add-frombytes}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/add/fromBytes</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_add_fromBytes</span>
</div>

Import a file from inline base64 data (up to 64 MiB HTTP body) or from a previously spooled [`POST /api/v1/upload`](../connect/files.md#uploads) ticket ID (up to 2 GiB).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` *(required)* | `string` | Filename with extension (e.g. `screenshot.png`). |
| `data` | `string` | *One of `data` / `upload`.* Raw base64 string or `data:<mime>;base64,...` URI. |
| `upload` | `string` | *One of `data` / `upload`.* 32-hex upload ID returned by `POST /api/v1/upload` (web tokens only, single-use, 10-minute expiry). |
| `url` | `string` | Source URL recorded on the item (overridden by `sourceUrl` if both are given). |
| `onDuplicate` | `string` | `keep`, `skip` or `tell`. Default: `"keep"`. |
| `folders` | `number[]` | Library folder IDs to place the new item in (first folder determines managed disk location). Default: `[]`. |
| `tags` | `string[]` | Tag names to assign (created automatically if missing). Default: `[]`. |
| `annotation` | `string` | Notes for the new item. |
| `sourceUrl` | `string` | Source URL recorded on the new item (takes precedence over `url` if both are given). |
| `rating` | `number` | Star rating `0`–`5`. |
| `favorite` | `boolean` | Mark the new item as a favorite. |
| `explicit` | `boolean` | Mark the new item as explicit. |
| `fields` | `Record<string, unknown>` | Custom field values by key. |
| `requestId` | `string` | Idempotency token (max 128 chars, 10-minute window). |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Added`](../types/item.md#added).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/add/fromBytes \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"name":"pixel.png","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==","tags":["test"]}'
    ```

=== "JavaScript"

    ```javascript
    const added = await curio.item.add.fromBytes({
      name: 'pixel.png',
      data: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
      tags: ['test'],
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"item_add_fromBytes","arguments":{"name":"note.txt","data":"SGVsbG8gQ3VyaW8K"}}}
    ```

**Example response**

```json
{ "success": true, "ids": ["0194b7c2-3c4d-7e5f-8011-223344556677"], "errors": [] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added). Returns `400 bad_request` on invalid base64 or expired/missing upload ID.

---

## item.add.bookmark {#item-add-bookmark}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/add/bookmark</span>
  <span class="curio-badge">Permission: files.write</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_add_bookmark</span>
</div>

Save any web address directly as a `.url` link item without downloading the target resource. For batch URL saving with plugin URL handlers or `onDuplicate` checks, use [`item.add.fromUrls`](#item-add-fromurls) with `as: "link"`.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `url` *(required)* | `string` | Target web URL saved in the `.url` link and recorded as the item's source URL. |
| `name` | `string` | Bookmark title. Default: `url`. |
| `thumbnail` | `string` | Custom thumbnail as base64 or a `data:` picture, scaled to a thumbnail and stored as the link is created (skips background link preview fetching). |
| `folders` | `number[]` | Library folder IDs to place the new item in (first folder determines managed disk location). Default: `[]`. |
| `tags` | `string[]` | Tag names to assign (created automatically if missing). Default: `[]`. |
| `annotation` | `string` | Notes for the new item. |
| `sourceUrl` | `string` | Optional source URL metadata override (defaults to `url` if omitted; does not change the `.url` link target). |
| `rating` | `number` | Star rating `0`–`5`. |
| `favorite` | `boolean` | Mark the new item as a favorite. |
| `explicit` | `boolean` | Mark the new item as explicit. |
| `fields` | `Record<string, unknown>` | Custom field values by key. |
| `requestId` | `string` | Idempotency token (max 128 chars, 10-minute window). |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Added`](../types/item.md#added).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/add/bookmark \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"url":"https://zensical.org/","name":"Zensical Docs","tags":["docs"]}'
    ```

=== "JavaScript"

    ```javascript
    const added = await curio.item.add.bookmark({
      url: 'https://zensical.org/',
      name: 'Zensical Docs',
      tags: ['docs'],
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"item_add_bookmark","arguments":{"url":"https://zensical.org/","name":"Zensical Docs"}}}
    ```

**Example response**

```json
{ "success": true, "ids": ["0194b7c3-4d5e-7f60-9122-334455667788"], "errors": [] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added).

---

## item.add.beside {#item-add-beside}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/item/add/beside</span>
  <span class="curio-badge">Permission: files.write (+ files.outside for external path)</span>
  <span class="curio-badge curio-badge--muted">Target: Library</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: item_add_beside</span>
</div>

Create a new item beside an existing item, copying its folder memberships, tags, rating, notes, source URL and custom fields.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `id` *(required)* | `string \| number` | Existing item UUID or row ID to inherit metadata and folders from. |
| `path` | `string` | *One of `path` / `data`.* File path on disk (requires `files.outside` unless created in plugin's run folder). |
| `data` | `string` | *One of `path` / `data`.* File bytes as base64 or `data:` URI. |
| `name` | `string` | Filename with extension for the new item. Default: Source item name + new extension. |
| `role` | `string` | Groups the file into the item with this companion role (as in [`item.group`](item-grouping.md#item-group), such as `version`) instead of making it an item of its own. It is then written where the item's file is, also in a location. |
| `library` | `string` | Routing parameter: library ID from [`library.list`](libraries.md#library-list), folder path or name. Not allowed for plugin callers. Defaults to the default library. |

**Returns** [`Added`](../types/item.md#added).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/item/add/beside \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"id":"0194b7a2-8c1e-7a40-b2d1-3f9e81c4a012","path":"C:\\Temp\\dawn_clouds.webp","name":"dawn_clouds.webp"}'
    ```

=== "JavaScript"

    ```javascript
    const added = await curio.item.add.beside({
      id: item.id,
      data: webpDataUrl,
      name: 'dawn_clouds.webp',
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"item_add_beside","arguments":{"id":"0194b7a2-...","path":"C:\\Temp\\dawn_clouds.webp"}}}
    ```

**Example response**

```json
{ "success": true, "ids": ["0194b7c4-5e6f-7071-a233-445566778899"], "errors": [] }
```

**Events and errors** Emits [`items.added`](../events/items.md#items-added). For large plugin-page outputs without base64 overhead, use [`item.writeUrl`](item-files.md#item-writeurl) with `mode: "beside"`.
