# Surfaces

Plugins can open standalone desktop windows, mount workspace views beside the main grid, embed custom Settings panels inside **Settings › Plugins** and add declarative query panels to the Library sidebar.

See [Window, view and panel declarations](../manifest/surfaces.md) and [plugin.json `settings`](../manifest/index.md#settings) for the full key schemas.

## Windows

Declare standalone windows under `windows[]`:

```json
{
  "windows": [
    {
      "id": "convert",
      "title": "Convert pictures",
      "page": "convert.html",
      "icon": "transform",
      "width": 640,
      "height": 520,
      "multiple": false
    }
  ]
}
```

- **Single instance (`multiple: false`)**: Opening the window again focuses the existing window and sends a fresh [`plugin.run`](../hooks/lifecycle.md#plugin-run) event with the new items or URLs (default).
- **Multiple instances (`multiple: true`)**: Each launch opens an independent window.
- **Discovery**: Every declared window appears in the **Plugins** toolbar menu and in **Edit layout** as a placeable toolbar button.

## Views

Declare main-area views under `views[]`:

```json
{
  "views": [
    {
      "id": "stats",
      "title": "Library stats",
      "page": "stats.html",
      "icon": "chart-bar"
    }
  ]
}
```

- A view plugin mounts in the center pane beside the item grid and **Tag Manager** (`view: "view:<plugin>/<view>"`).
- Switching away from the view keeps the iframe loaded in memory and notifies it via [`plugin.hide`](../hooks/lifecycle.md#plugin-hide) and [`plugin.show`](../hooks/lifecycle.md#plugin-show).
- While a view is active, calling [`selection.set`](../../api/operations/selection.md#selection-set) selects any item in the library so Curio's Inspector displays that item's details beside the view's UI.
- [`view.showItems`](../../api/operations/view.md#view-showitems) shows items in Curio's own grid as what the view lists, in the order given, while the page stays loaded behind it. Choosing the view in the sidebar once more clears the search and returns to the page. Layouts, card size, selection, menus and the Filter bar work as in any other view. Sorting and grouping are fixed, and **Spectrum** isn't offered, as it orders by color.
- With [`query`](../manifest/surfaces.md#views-query) set, the page draws the items itself, as a map or a timeline does, while Curio's search, Filter bar and **Display** settings apply to it. See [Showing items in another way](#showing-items-in-another-way).
- With [`search`](../manifest/surfaces.md#views-search) set, the search box in the toolbar belongs to the view while it shows. The page receives the text as [`plugin.search`](../hooks/interaction.md#plugin-search).

### Showing items in another way

A view with a `query` reads what Curio finds and draws it:

```javascript
async function draw({ query, display }) {
  const { ids, values: [lat, lon] } = await curio.item.values({ query, keys: ['gps_lat', 'gps_lon'] })
  // ids[i] was taken at lat[i], lon[i]; display.size and display.name say how its card looks
}
curio.on('view.changed', ({ data }) => data.view === 'view:example.map/map' && draw(data))
draw(await curio.view.get())
```

- [`item.values`](../../api/operations/item-reads.md#item-values) reads a few fields of every item found in one call.
- [`view.cards`](../../api/operations/view.md#view-cards) gives the texts Curio's cards show below items, following **Display**, and [`view.setDisplay`](../../api/operations/view.md#view-setdisplay) changes their size.
- [`selection.set`](../../api/operations/selection.md#selection-set) shows items in the Inspector, [`selection.menu`](../../api/operations/selection.md#selection-menu) opens their right-click menu and [`viewer.open`](../../api/operations/viewer.md#viewer-open) opens one, returning to the view when closed.

## Launching

Windows and views launch in three ways:

1. From the **Plugins** menu or a toolbar button placed in **Edit layout** (receives `{ window: "<id>", items: [selectedIds] }` or `{ view: "<id>" }`).
2. From an [`actions[]`](actions.md) entry using `"opens": "<windowId>"` or `"opens": "view:<viewId>"` (receives `{ action: "<actionId>", items: [ids] }`).
3. From a [`urls[]`](urls.md) handler using `"opens": "<windowId>"` or `"opens": "view:<viewId>"` (receives `{ handler: "<handlerId>", urls: [...], place: { ... } }`).

## Settings

Set top-level `"settings": "settings.html"` in `plugin.json`:

- Curio embeds `settings.html` inside the plugin's expanded card in **Settings › Plugins** and resizes its iframe height to fit its content.
- Start with `<body hidden>` and set `document.body.hidden = false` once the controls show their values. The card then unfolds in one step at its final height. It waits up to 400 ms, so show something sooner when a value takes longer.
- Read and write persistent computer-wide preferences with [`plugin.settings.get`](../../api/operations/plugin.md#plugin-settings-get) and [`plugin.settings.set`](../../api/operations/plugin.md#plugin-settings-set) without extra permissions. Other open pages of the plugin receive [`plugin.settingsChanged`](../hooks/lifecycle.md#plugin-settingschanged).

## Context & close

- **Launch context**: Listen to [`plugin.run`](../hooks/lifecycle.md#plugin-run). Because it is sticky, registering a listener after page load still receives the launch payload, and re-triggering an action while the window or view is open delivers the new payload without reloading the page.
- **Closing a window or popover**: Call [`plugin.close()`](../../api/operations/plugin.md#plugin-close) to close a standalone plugin window, or `plugin.close({ result })` inside a [`ui.popover`](../../api/operations/ui.md#ui-popover) page to resolve the caller's promise with a structured result.

## Panels

For sidebar query shortcuts without HTML or JavaScript, declare [`panels[]`](search.md#panels) with a `title`, optional `text` and `filters[]` array. Curio renders the panel natively inside the Library sidebar.
