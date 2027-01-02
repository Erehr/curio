# Actions, URLs & downloaders

Keys inside `plugin.json`'s `actions[]`, `urls[]` and `downloaders[]` arrays. See [Actions](../contributions/actions.md), [URL handlers](../contributions/urls.md) and [Downloaders](../contributions/downloaders.md).

## actions[].id {#actions-id}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Unique action identifier within the plugin. Combined with the plugin ID for shortcut storage and user Action steps.

## actions[].title {#actions-title}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Display label shown in the item context menu, the **Plugins** menu, **Settings › Shortcuts** and the Actions builder.

## actions[].icon {#actions-icon}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge curio-badge--muted">Default: ""</span></div>
Tabler icon name rendered beside the action title.

## actions[].where {#actions-where}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: ["item-menu"]</span></div>
Places where the action appears:

| Value | Where it appears |
|---|---|
| `"item-menu"` | Right-click context menu of selected items, and of folders, smart folders and locations for the items in them and their subfolders (default when omitted). An action that doesn't fit is left out. |
| `"toolbar"` | Main toolbar **Plugins** menu (under the plugin's menu). An action that doesn't fit is disabled. |
| `"step"` | Reusable step inside user-created [Actions](../../features/organize/actions.md). Supported only for program actions (`run`), not page actions (`opens`). |

## actions[].key {#actions-key}
<div class="curio-meta"><span class="curio-badge">string | null</span><span class="curio-badge curio-badge--muted">Default: null (unbound)</span></div>
Default keyboard shortcut string (for example `"Ctrl+Shift+R"`). If it collides with a Curio shortcut, it starts unassigned. Users can rebind or clear it in **Settings › Shortcuts**.

## actions[].selection {#actions-selection}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge curio-badge--muted">Default: "some"</span></div>
Number of items the action needs. On folders, smart folders and locations, only items matching `kinds` and `exts` count.

| Value | Fits when |
|---|---|
| `"one"` | Exactly 1 item is selected. |
| `"many"` | 2 or more items are selected. |
| `"some"` | 1 or more items are selected (default). |
| `"any"` | Always, including with zero items selected. On folders, smart folders and locations, with 1 or more. |

## actions[].kinds {#actions-kinds}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: [] (all kinds)</span></div>
Item kinds every selected item must belong to (for example `["image"]` or `["video", "audio"]`). Empty allows all kinds. On folders, smart folders and locations, the action gets the items of these kinds and skips the others.

## actions[].exts {#actions-exts}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: [] (all extensions)</span></div>
Lowercase file extensions (without leading dots) every selected item must have. Empty allows all extensions. On folders, smart folders and locations, the action gets the items with these extensions and skips the others.

## actions[].opens {#actions-opens}
<div class="curio-meta"><span class="curio-badge">string | null</span><span class="curio-badge curio-badge--muted">Default: null</span></div>
Opens one of the plugin's UI surfaces with the selected items delivered via [`plugin.run`](../hooks/lifecycle.md#plugin-run): pass a window `id` from `windows[]` or `"view:<id>"` for a view from `views[]`. Mutually exclusive with `run`.

## actions[].run {#actions-run}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Argv array of a program to run on the selected items (requires the `exec` permission). Relative executable paths resolve against the plugin folder. Curio passes the selection payload as JSON on `stdin` and provides a scoped run token via environment variables; see [Action and URL handler programs](../programs/action-url.md). Mutually exclusive with `opens`.

## urls[].id {#urls-id}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Unique URL handler identifier within the plugin.

## urls[].title {#urls-title}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Human-readable description of the URL handler shown in **Settings › Plugins** and job progress notices.

## urls[].patterns {#urls-patterns}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge">Required</span></div>
Full URL wildcard patterns matched case-insensitively when URLs are dropped, pasted or sent via [`item.add.fromUrls`](../../api/operations/item-add.md#item-add-fromurls). Use `*` to match any run of characters (for example `"https://www.youtube.com/watch*"` or `"https://vimeo.com/*"`).

## urls[].opens {#urls-opens}
<div class="curio-meta"><span class="curio-badge">string | null</span><span class="curio-badge curio-badge--muted">Default: null</span></div>
Window ID or `"view:<id>"` opened with the matched URLs delivered in [`plugin.run`](../hooks/lifecycle.md#plugin-run). Mutually exclusive with `run`.

## urls[].run {#urls-run}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Argv array of a program executed with the matched URLs on `stdin` (requires the `exec` permission). Relative executable paths resolve against the plugin folder. See [Action and URL handler programs](../programs/action-url.md). Mutually exclusive with `opens`.

## downloaders[].id {#downloaders-id}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Unique downloader identifier within the plugin. Combined with the plugin ID (`<plugin>/<id>`) for enable/disable toggles and concurrency tracking.

## downloaders[].title {#downloaders-title}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge">Required</span></div>
Display label shown in the **Downloads** window, route preview and **Settings › Plugins**.

## downloaders[].icon {#downloaders-icon}
<div class="curio-meta"><span class="curio-badge">string</span><span class="curio-badge curio-badge--muted">Default: ""</span></div>
Tabler icon name rendered beside the downloader title in the **Downloads** window.

## downloaders[].domains {#downloaders-domains}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Hostnames matched case-insensitively against URL hosts and subdomains (for example `"youtube.com"` matches `www.youtube.com` and `music.youtube.com`). At least one of `domains` or `patterns` must be non-empty.

## downloaders[].patterns {#downloaders-patterns}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Whole-URL wildcard patterns (`*`) matched case-insensitively against the full URL. Specific `patterns` outrank `domains` when multiple downloaders match the same URL.

## downloaders[].page {#downloaders-page}
<div class="curio-meta"><span class="curio-badge">string | null</span><span class="curio-badge curio-badge--muted">Default: null</span></div>
HTML file inside the plugin folder loaded as a hidden downloader runner frame (`plugin.download` / `plugin.downloadCancel`). Mutually exclusive with `run`.

## downloaders[].run {#downloaders-run}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Argv array of a program executed directly by the download queue (requires `exec`). Supports `{os}`, `{arch}` and `{exe}` placeholders in executable paths. Reads one JSON line on `stdin` and writes JSON-lines events to `stdout`. Mutually exclusive with `page`.

## downloaders[].settings {#downloaders-settings}
<div class="curio-meta"><span class="curio-badge">string | null</span><span class="curio-badge curio-badge--muted">Default: null</span></div>
Optional HTML file inside the plugin folder rendered inside the downloader's collapsible card in the **Downloads** window.

## downloaders[].concurrency {#downloaders-concurrency}
<div class="curio-meta"><span class="curio-badge">number</span><span class="curio-badge curio-badge--muted">Default: 2</span></div>
Maximum simultaneous active downloads for this downloader (clamped to `1..=8`).

## downloaders[].priority {#downloaders-priority}
<div class="curio-meta"><span class="curio-badge">number</span><span class="curio-badge curio-badge--muted">Default: 0</span></div>
Tie-breaker when two enabled downloaders match a URL with equal specificity; higher values win.

## downloaders[].tools {#downloaders-tools}
<div class="curio-meta"><span class="curio-badge">string[]</span><span class="curio-badge curio-badge--muted">Default: []</span></div>
Optional subset of the plugin's declared `tools[]` required by this specific downloader (used for missing-tool notices in the **Downloads** window). Defaults to the plugin's `tools[]`.

## Example

```json
{
  "actions": [
    {
      "id": "upscale",
      "title": "Upscale image",
      "icon": "arrows-maximize",
      "where": ["item-menu", "viewer", "step"],
      "key": "Ctrl+Shift+U",
      "selection": "some",
      "kinds": ["image"],
      "exts": ["png", "jpg", "jpeg", "webp"],
      "run": ["python", "upscale.py"]
    },
    {
      "id": "open-sheet",
      "title": "Contact sheet",
      "icon": "layout-grid",
      "where": ["item-menu", "toolbar"],
      "selection": "many",
      "kinds": ["image"],
      "opens": "sheet"
    }
  ],
  "urls": [
    {
      "id": "youtube",
      "title": "Download YouTube video",
      "patterns": ["https://www.youtube.com/watch*", "https://youtu.be/*"],
      "run": ["python", "download_yt.py"]
    }
  ]
}
```
