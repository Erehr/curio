# Scopes

The **Library** sidebar switches between built-in views, pinned shortcuts, folders, smart folders, indexed locations and the Tag Manager.

## Built-in views {#quick-views}

Built-in views sit at the top of the **Library** sidebar with live asset counts:

| View | What it shows |
|---|---|
| **All** | Every non-trashed asset in the library, including managed files and indexed locations. |
| **Favorites** | Every non-trashed asset marked with **Favorite** from the Inspector, **Rating › Favorite**, `item.update` or the **Toggle favorite** shortcut. |
| **Uncategorized** | Assets that do not belong to any library folder. Assets indexed in place inside Locations are excluded. |
| **Untagged** | Assets that have no tags attached. |

## Recent & Random

- **Recently used**: Shows recently opened assets, in the viewer or another program, newest first.
- **Random**: Displays the library in a shuffled order. It stays the same until **Shuffle again** in the toolbar deals a new one.

Both keep their own order: **Sort by** shows it and can't be changed, and **Group by** isn't available. Layout, size and card settings are those of **All**.

## Missing & Trash

- **Missing & offline**: Collects assets whose files are unreachable. It separates **Storage offline** (an unplugged drive or disconnected share) from **Missing** (the drive is online, but the file moved or disappeared outside Curio). Folders whose directory was deleted outside Curio are listed there too. See [Recover files and library data](../help/storage.md).
- **Trash**: Lists trashed assets and folder entries to **Restore** them or remove them permanently with **Empty trash**. See [File operations and trash](../organize/file-actions.md).

## Trees & tags

- **Folders**: Click a folder to view its assets. Toggle **Show subfolders** and **Show subfolder contents** independently in the **Display** popover to show subfolder cards above the grid or include nested assets.
- **Locations**: Expand an indexed Location in the sidebar to browse its directory tree on disk. Clicking a location root or subdirectory supports the same **Show subfolders** and **Show subfolder contents** controls and full breadcrumbs as folders.
- **Smart Folders**: Click a smart folder to evaluate its live query. Smart folders with **Automatic subfolders** expand in the sidebar into dynamic virtual subfolders by date, rating, type, extension, tag or custom field. See [Build smart folders](../search/smart-folders.md).
- **Pinned**: Drag or pin frequent folders, smart folders, tags and location directories into **Pinned** at the top of the sidebar. Drag entries inside **Pinned** to reorder them.
- **Tags**: Opens the full-screen **Tag Manager**. Clicking a tag in the sidebar, the Inspector or the Tag Manager opens the view of that tag, where the search and all filters work as in a folder.
- **Tag groups**: A tag group's view shows the assets with any of its tags, with cards for its subgroups above them. **Show subgroups** and **Show subgroup contents** in the **Display** popover work as they do for folders.

## History

- **History navigation**: Use the toolbar **Back** (++alt+left++) and **Forward** (++alt+right++) buttons, or the mouse side buttons. Configure side buttons in **Settings › Controls › Mouse side buttons** as *Back / forward*, *Previous / next item* or *Nothing*. When the viewer is open, **Back** returns to the grid before stepping through earlier views. Each step returns to the view as it was left, with its search, filters and scroll position, while a locked filter stays as it is. The last 100 steps are kept until another library is opened or Curio is closed.
- **Breadcrumbs**: The toolbar breadcrumb shows the path to the active folder, smart folder or location directory. Click any parent segment to jump to that level.

## Selection

Multi-selection works across Grid, Masonry, Justified, List and Spectrum views:

| Action | Gesture or shortcut |
|---|---|
| Select one asset or subfolder card | Single click |
| Open asset or subfolder | Double-click or ++enter++ |
| Select a contiguous range | ++shift+click++, or ++shift+arrow-keys++ between assets |
| Toggle individual assets or subfolder cards in selection | ++ctrl+click++ |
| Select all assets in the current view | ++ctrl+a++ |
| Select an entire display group | Right-click a **Group by** header › **Select items in group** |
| Clear selection | Click empty space or press ++escape++ |
| Drag marquee selection | Drag on empty grid background to lasso assets |
