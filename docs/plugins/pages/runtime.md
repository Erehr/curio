# Runtime

Plugin pages are standard HTML, CSS and JavaScript documents rendered inside sandboxed iframes connected to Curio through `/curio/ui/curio.js`.

## Frame roles

Curio attaches a `role` to every mounted plugin frame and exposes it on `document.documentElement` as `.curio-role-<role>`:

| Role | Mounted where | Lifecycle |
|---|---|---|
| `window` | Dedicated standalone plugin window (`windows[]`) | Closed via titlebar or `plugin.close()`. |
| `view` | Main workspace beside the grid and Tag Manager (`views[]`) | Stays loaded when switching away; receives `plugin.hide` and `plugin.show`. |
| `widget` | Inspector or Library sidebar (`widgets[].page`) | Resizes to body height (0 px hides the widget); receives `plugin.selection`; `document.title` updates the widget heading. |
| `viewer` | Main viewer pane (`formats[].viewer`) | Stays loaded across adjacent items; receives `plugin.item` and `plugin.tool`; drives the toolbar via `viewer.setTools`. |
| `settings` | Inline inside **Settings › Plugins** (`settings`) | Resizes to body height; reads and writes `plugin.settings`. |
| `popover` | Anchored overlay opened via `ui.popover` | Resizes to body height; receives `data` via `plugin.run`; closes with `plugin.close({ result })`. |
| `thumbnail` / `extractor` | Hidden background frames (`thumbnail_page`, `extractors[].page`) | Queued requests via `plugin.thumbnail` or `plugin.extract`; answered via `curio.thumbnailDone` or `curio.extractDone`. |

## Origins

Every plugin receives a dedicated origin computed from its ID and a hash (`<label>`):

- **Linux and macOS (WebKit)**: `plugin://<label>/<plugin-id>/<path>`
- **Windows (WebView2)**: `http://plugin.<label>.localhost/<plugin-id>/<path>`

Always reference the plugin's own scripts, CSS, WebAssembly and images with relative paths (`src="app.js"`, `href="style.css"`) and Curio's shared runtime with `/curio/ui/...` (`/curio/ui/curio.js`, `/curio/ui/curio.css`). Never hardcode the origin. Path traversal outside the plugin folder (including through symlinks) is refused, and no other plugin's files are served under the plugin's origin.

## Sandbox & CSP

Curio serves plugin pages with a strict Content Security Policy:

- **No inline `<script>` or `eval`**: Load JavaScript from external files (`<script src="/curio/ui/curio.js"></script>` and `<script type="module" src="app.js"></script>`).
- **No form navigation**: The sandbox omits `allow-forms`; handle button `click` events or call `e.preventDefault()` on `submit`.
- **WebAssembly & blobs**: WebAssembly (`wasm-unsafe-eval`) is allowed, along with `data:` or `blob:` images and `blob:` styles, fonts and child iframes (used by `foliate-js` book sections). Scripts inside `blob:` child iframes are blocked.
- **Network isolation**: Without `network`, `connect-src` allows only the plugin's own origin, `/curio/ui/`, `data:` and `blob:`. With `network`, it allows only the hostnames declared in `plugin.json`'s `network[]` (or any `https:` or `wss:` host when `network[]` is empty). A site that sends no CORS headers is read with [`net.request`](../../api/operations/net.md) instead of `fetch`.
- **WebView storage**: Each plugin origin gets isolated `localStorage` and IndexedDB, but treat them as caches only and use [`plugin.state` or `plugin.settings`](state.md) for persistent data. Service workers are blocked.

## Other devices

Windows, views, widgets and viewers also show on [another device](../../features/libraries/sharing.md) that opens the library, in a browser, in the Android app or in Curio on another computer, unless the plugin has the `exec` or `files.outside` permission. A window opens as a dialog over the library, or over the whole screen of a phone. The page and its calls stay the same, with these differences:

- **No origin**: The frame has the opaque origin `null`, so `localStorage`, IndexedDB and cookies throw a `SecurityError`. Keep what has to last in [`plugin.state`](state.md) and wrap optional storage in `try`.
- **Workers**: `new Worker(url)` fails without an origin, and so does a module worker from a `blob:` address. A classic worker from a `blob:` address that calls `import(url)` works, as does [`plugin.state`](state.md) in place of `BroadcastChannel`, whose messages never arrive there:

    ```javascript
    const start = (url) => new Worker(URL.createObjectURL(new Blob([`import(${JSON.stringify(String(url))})`], { type: 'text/javascript' })))
    const worker = start(new URL('./worker.js', import.meta.url))
    ```

    Messages sent before the import ends are lost, so let the worker say when it is ready.
- **Addresses**: Pages come from an address under Curio's own that is different for every device. Relative paths, `/curio/ui/...` and the URLs from `item.fileUrl`, `item.previewUrl`, `item.writeUrl` and `archive.entryUrl` work unchanged.
- **Its own window**: `selection.*`, `view.*`, `viewer.*` and `ui.*`, and the events about them, are about the window on that device. `app.theme` is its theme.
- **On the computer only**: Operations that use the computer itself answer `not_allowed`, such as `process.run`, `tool.download`, `dialog.*`, `item.reveal`, `item.open` with `how: "app"` and `download.*`. Hidden pages, settings pages and program actions run only there.
- **Typed options**: [`plugin.settings`](state.md) leaves out what is typed into an option of the plugin's [downloader](../contributions/downloaders.md), such as an API key, and refuses to set it. Choices and switches work as usual. Keep a key there and not under another name, which Curio can't recognize as private. Use it in a hidden page or a program, which run on the computer.
- **Servers**: A [server](../../features/libraries/server.md#what-needs-a-desktop) has no window, so thumbnail pages wait until the library is open in Curio on a computer. Downloader and extractor pages run there [without a window](../contributions/downloaders.md#without-a-window), and so do command extractors and thumbnailers.
- **Phone libraries**: Libraries kept in the Android app have [plugins of their own](../../features/libraries/android.md#plugins). Their pages have no origin either, but they show in the library's own window: hidden pages, settings pages, `download.*` and typed options work as on a computer. Files can't be opened in other apps, and a plugin that asks for `exec` isn't loaded.
- **Small screens**: Lay the page out for a width of 360 px. The [`.tool-page` layout](appearance.md) does so by itself below 620 px, with its side column behind an **Options** button in the footer.

## Connecting

```html
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <link rel="stylesheet" href="/curio/ui/curio.css">
  <script src="/curio/ui/curio.js"></script>
  <script type="module" src="app.js"></script>
</head>
<body>
  <main id="root"></main>
</body>
</html>
```

```javascript
// app.js
const curio = Curio.connect()
const info = await curio.app.info()
```

Calling `Curio.connect()` with no arguments selects the `bridge` transport (`window.parent.postMessage`), authenticates as the plugin and needs no API token.

## Scoping

Every call from a plugin page targets the **originating library** (and its main window for `selection.*`, `view.*`, `viewer.*`, `ui.*` and `dialog.*`). Calling `curio.forLibrary(...)` throws `Curio.Error` (`code: "not_allowed"`).

## Focus & keys

`curio.js` forwards unhandled `keydown` events (outside `<input>`, `<textarea>`, `<select>` and `contenteditable`) to the Curio host window so navigation shortcuts (`ArrowLeft`, `ArrowRight`, `Escape` and viewer controls) continue working while a plugin page has focus:

- Call `event.preventDefault()` on any key the page handles itself to stop it from reaching Curio.
- Curio accepts forwarded keys only from the currently focused frame and ignores shortcuts that change data or reach other programs (such as paste, export and running actions). With `metadata.write`, the keys for ratings work from any page, and those for moving to the Trash, renaming, tags and folders work from a [view](../contributions/surfaces.md#views). They act on the items selected with [`selection.set`](../../api/operations/selection.md#selection-set).
- `curio.js` suppresses the WebView's default browser context menu (Back, Reload, Print) everywhere except inside text inputs or text selections.

## Lifecycle

- Subscribe to [`plugin.hide`](../hooks/lifecycle.md#plugin-hide) and [`plugin.show`](../hooks/lifecycle.md#plugin-show) to pause animations, WebGL loops or timers while the view or window is hidden.
- Subscribe to [`plugin.beforeExit`](../hooks/lifecycle.md#plugin-beforeexit) (fired synchronously on `pagehide`) for final synchronous cleanup. Async API calls will not finish once `beforeExit` fires.
- Curio unsubscribes all remote event streams when an iframe detaches or reloads, and `sub.close()` should still be called on subscriptions no longer needed.
