# view

Operations for inspecting and driving what an open Curio window shows: its sidebar scope, search bar text, font sample text, Filter bar chips and single-filter navigation. All operations target a **window** and require the `ui` permission. Most accept an optional `window` or `library` and return the updated [`View`](../types/runtime.md#view).

## view.get {#view-get}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/get</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_get</span>
</div>

Return the active scope, search text, effective combined query, item count, workspace mode and font sample text of a window.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/get \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" -d '{}'
    ```

=== "JavaScript"

    ```javascript
    const view = await curio.view.get()
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"view_get","arguments":{}}}
    ```

**Example response**

```json
{
  "show": "folder",
  "id": 3,
  "path": null,
  "name": "References",
  "search": "",
  "query": "rating >= 4",
  "count": 48,
  "view": "grid",
  "sample": { "text": "" },
  "display": { "size": 200, "name": true, "extension": false, "badge": true, "fields": ["tags"] }
}
```

**Events and errors** Read-only. Returns `403 not_allowed` without `ui`, `404 not_found` for an unknown `window`, `404 unknown_library`, `409 no_window` if no window is open or `503 busy` if the window does not answer within 15 seconds.

---

## view.show {#view-show}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/show</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_show</span>
</div>

Navigate the target window to a quick view, folder, smart folder, tag, tag group or location. Clears the selection, and also the active search and Filter bar chips unless the window's **Filter lock** is enabled.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `what` *(required)* | `string` | `all`, `favorites`, `uncategorized`, `untagged`, `recent`, `random`, `trash`, `missing`, `folder`, `smartFolder`, `tag`, `tagGroup` or `location`. |
| `id` | `string \| number` | *For `folder`, `smartFolder`, `tag`, `tagGroup`, `location`.* Numeric ID for folder/smartFolder/tagGroup/location; name or numeric ID for `tag`. |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/show \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"what":"folder","id":3}'
    ```

=== "JavaScript"

    ```javascript
    const view = await curio.view.show({ what: 'tag', id: 'sky' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"view_show","arguments":{"what":"folder","id":3}}}
    ```

**Example response**

```json
{ "show": "folder", "id": 3, "path": null, "name": "References", "search": "", "query": "", "count": 120, "view": "grid", "sample": { "text": "" } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` for unknown `what` or missing `id`, `403 not_allowed` without `ui`, `404 not_found` if target folder/smartFolder/tag/location or `window` does not exist, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.setSearch {#view-setsearch}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/setSearch</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_setSearch</span>
</div>

Set the text in the target window's search box (plain words and `"quoted phrases"`, searched across the ticked search scopes, with a `-` before those to leave out). Pass `""` to clear.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `text` *(required)* | `string` | Plain search text (max 10,000 characters; empty string clears). |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/setSearch \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"text":"landscape sunset"}'
    ```

=== "JavaScript"

    ```javascript
    const view = await curio.view.setSearch({ text: 'landscape sunset' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"view_setSearch","arguments":{"text":"landscape sunset"}}}
    ```

**Example response**

```json
{ "show": "all", "id": null, "path": null, "name": "All", "search": "landscape sunset", "query": "(\"landscape\" OR folder CONTAINS \"landscape\" OR ext CONTAINS \"landscape\") AND (\"sunset\" OR folder CONTAINS \"sunset\" OR ext CONTAINS \"sunset\")", "count": 29, "view": "grid", "sample": { "text": "" } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` if `text` exceeds 10,000 characters, `403 not_allowed` without `ui`, `404 not_found` for an unknown `window`, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.setSample {#view-setsample}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/setSample</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_setSample</span>
</div>

Set the shared sample string rendered by the List view's **Font sample** column and the **Fonts** viewer. Pass `""` to restore each font's own default script sample.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `text` | `string` | Sample text (max 1,000 characters; `""` resets to per-font default). Default: Unchanged. |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/setSample \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"text":"Sphinx of black quartz, judge my vow"}'
    ```

=== "JavaScript"

    ```javascript
    await curio.view.setSample({ text: 'Sphinx of black quartz, judge my vow' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"view_setSample","arguments":{"text":"The quick brown fox"}}}
    ```

**Example response**

```json
{ "show": "all", "id": null, "path": null, "name": "All", "search": "", "query": "", "count": 420, "view": "grid", "sample": { "text": "Sphinx of black quartz, judge my vow" } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` if `text` exceeds 1,000 characters, `403 not_allowed` without `ui`, `404 not_found` for an unknown `window`, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.setDisplay {#view-setdisplay}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/setDisplay</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_setDisplay</span>
</div>

Set the size of the cards, as the **Size** slider in **Display** does. The size is kept for the folder or view shown. A [view](../../plugins/contributions/surfaces.md#views) that draws items itself uses it for its own zooming, such as **Ctrl** with the wheel.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `size` *(required)* | `number` | Card size in pixels, from 60 to 640. Kept within what the window has room for. |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view), whose `display.size` is the size set.

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/setDisplay \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"size":240}'
    ```

=== "JavaScript"

    ```javascript
    const { display } = await curio.view.setDisplay({ size: 240 })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"view_setDisplay","arguments":{"size":240}}}
    ```

**Example response**

```json
{ "show": "all", "id": null, "path": null, "name": "All", "search": "", "query": "", "count": 420, "view": "grid", "sample": { "text": "" }, "display": { "size": 240, "name": true, "extension": false, "badge": true, "fields": ["tags"] } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` without a numeric `size`, `403 not_allowed` without `ui`, `404 not_found` for an unknown `window`, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.setFilters {#view-setfilters}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/setFilters</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_setFilters</span>
</div>

Replace the active Filter bar selections in the target window. Any filter omitted from the request is cleared (passing `{}` clears all filters).

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `tags` | `(string \| number)[]` | Include tags by name or ID. Default: `[]`. |
| `tagRule` | `string` | `any`, `all` or `exactly`. Default: `"any"`. |
| `tagsNot` | `(string \| number)[]` | Exclude tags by name or ID. Default: `[]`. |
| `untagged` | `boolean` | Include untagged items. Default: `false`. |
| `folders` | `number[]` | Include folder IDs. Default: `[]`. |
| `foldersNot` | `number[]` | Exclude folder IDs. Default: `[]`. |
| `ratings` | `number[]` | Star ratings `0`–`5`. Default: `[]`. |
| `favorite` | `boolean` | `true` for favorites only, `false` to exclude favorites. |
| `explicit` | `boolean` | `true` for explicit items only, `false` to exclude explicit items. |
| `kinds` | `string[]` | Item kinds (`image`, `video`, `audio`, `document`, `code`, `link`, `archive`, `font`, `model`, `other`). Default: `[]`. |
| `exts` | `string[]` | Lowercase extensions (`["png","webp"]`). Default: `[]`. |
| `color` | `string` | `#rrggbb` or `"grayscale"`. |
| `shapes` | `string[]` | `landscape`, `portrait`, `square`, `wide`, `tall`, `4:3`, `16:9`. Default: `[]`. |
| `addedWithin` | `number` | Added within N days. |
| `addedFrom`, `addedTo` | `string` | `YYYY-MM-DD` date bounds on import date. |
| `modifiedFrom`, `modifiedTo` | `string` | `YYYY-MM-DD` date bounds on file modification date. |
| `createdFrom`, `createdTo` | `string` | `YYYY-MM-DD` date bounds on file creation date. |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/setFilters \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"kinds":["image"],"ratings":[4,5],"shapes":["landscape"],"addedWithin":30}'
    ```

=== "JavaScript"

    ```javascript
    const view = await curio.view.setFilters({
      kinds: ['image'],
      ratings: [4, 5],
      shapes: ['landscape'],
      addedWithin: 30,
    })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"view_setFilters","arguments":{"kinds":["image"],"ratings":[5]}}}
    ```

**Example response**

```json
{ "show": "all", "id": null, "path": null, "name": "All", "search": "", "query": "kind = image AND (rating = 4 OR rating = 5) AND shape = landscape AND added WITHIN 30d", "count": 17, "view": "grid", "sample": { "text": "" } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` on invalid filter values, `403 not_allowed` without `ui`, `404 not_found` for unknown tag, folder or `window` IDs, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.showWith {#view-showwith}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/view/showWith</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: view_showWith</span>
</div>

Switch the window to **All** filtered by a single tag or custom field value. This matches clicking a tag or field chip in Curio's Inspector, leaving the filter chip visible so the user can widen or clear it.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `tag` | `string` | *Either `tag` or (`field` + `value`).* Tag name (max 500 characters). |
| `field` | `string` | *With `value`.* Custom field key. |
| `value` | `string \| number` | *With `field`.* Field value (max 1,000 characters). |
| `window` | `string` | Target window ID from [`library.list`](libraries.md#library-list). Not allowed for plugin callers. Defaults to the most recently focused window. |
| `library` | `string` | Target the window showing this library (ID, path or unique name). Not allowed for plugin callers. Defaults to the active window's library. |

**Returns** [`View`](../types/runtime.md#view).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/view/showWith \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" \
      -d '{"field":"lora","value":"detail_tweaker"}'
    ```

=== "JavaScript"

    ```javascript
    const view = await curio.view.showWith({ field: 'lora', value: 'detail_tweaker' })
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"view_showWith","arguments":{"tag":"portrait"}}}
    ```

**Example response**

```json
{ "show": "all", "id": null, "path": null, "name": "All", "search": "", "query": "lora = \"detail_tweaker\"", "count": 31, "view": "grid", "sample": { "text": "" } }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed). Returns `400 bad_request` if neither valid combination is provided or limits are exceeded, `403 not_allowed` without `ui`, `404 not_found` if `field` or `window` does not exist, `404 unknown_library`, `409 no_window` or `503 busy`.

---

## view.showItems {#view-showitems}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Show items in the window's grid as what the plugin's [view](../../plugins/contributions/surfaces.md#views) lists, in the order given. The view's page stays loaded behind the grid. If the person has gone elsewhere meanwhile, the list is kept and shows when they come back to the view.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[] \| null` | Items to show, up to 5,000. Those that no longer exist or are in the Trash are left out. `null` shows the view's page again. |
| `title` | `string` | Title of the list in place of the view's own. |
| `view` | `string` | ID of the view in `views[]`. Default: the plugin's first. |

**Returns** `{ shown: boolean }`, `false` when the view isn't what the window shows.

**Example request**

=== "Plugin page"

    ```javascript
    await curio.view.showItems({ ids: matches.map((m) => m.id) })
    ```

**Example response**

```json
{ "shown": true }
```

**Events and errors** Emits [`view.changed`](../events/windows.md#view-changed) with `show: "listed"`. Returns `400 bad_request` for more than 5,000 items, `403 not_allowed` without `ui` or outside a plugin caller, `404 not_found` if the plugin has no such view, `409 no_window` or `503 busy`.

---

## view.cards {#view-cards}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: ui</span>
  <span class="curio-badge curio-badge--muted">Target: Window</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Return what Curio's cards say below items, as set in **Display**: the name, the extension and the card fields, already formatted. For a [view](../../plugins/contributions/surfaces.md#views) that draws items itself.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `ids` *(required)* | `(string \| number)[]` | Items, up to 500. |

**Returns** [`Card[]`](../types/runtime.md#card), in the order of `ids`.

**Example request**

=== "Plugin page"

    ```javascript
    const cards = await curio.view.cards({ ids: visible })
    ```

**Example response**

```json
[{ "name": "Dawn clouds", "badge": "PNG", "explicit": false, "lines": [{ "text": "2560 × 1440" }, { "tags": [{ "name": "sky", "color": "#4aa3df" }] }, { "rating": 5 }] }]
```

**Events and errors** Read-only. [`view.changed`](../events/windows.md#view-changed) tells of changed **Display** settings. Returns `400 bad_request` for more than 500 items, `403 not_allowed` without `ui` or outside a plugin caller, `404 not_found` for an unknown item, `409 no_window` or `503 busy`.
