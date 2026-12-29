# Drag & drop

During a drag, Curio shows whether a drop will **link**, **move**, **copy**, **tag**, **restore** or **open** files. Dragging an indexed asset onto a folder never moves or renames its file on disk unless the location grants **Full** access and the change is confirmed.

## From desktop

| Drop | Disk effect | Library effect |
|---|---|---|
| **Desktop files or folders** → main grid (outside a folder) | New files copy into `<library>.curio/files/`; files already in this library are not duplicated | New assets added; dropped directories become nested Curio folders |
| **Desktop files or folders** → sidebar folder, Pinned folder, subfolder card or grid inside a folder | Same as above | New assets added and filed into that folder (receiving its auto-tags); already-known assets join that folder |
| **Files from another `.curio`'s `files/`** → Curio window | Always copied (libraries never share hard links) | New assets in this library |
| **One `.curio` library folder** → Curio window | Untouched | Opens that library |
| **One Eagle `.library` folder** → Curio window or folder | Hard-linked on the same drive, or copied across drives | Imports its assets, folders, tags and smart folders |

Indexed locations in the sidebar are not drop targets for desktop files. To add files to one, copy or move them into its folder in the file manager, or import them and use **Storage › Move to folder on disk**.

## From browser

Drag a picture or link from a web browser onto Curio's window or a sidebar folder:

- **Windows**: If the browser hands over image bytes directly, Curio saves them via its temporary `dropped/` folder into managed storage without re-downloading. When only a URL is provided, Curio downloads the target or saves a web link via [Save web links and downloads](../import/links.md).
- **Linux**: Curio reads the dropped URL and downloads the asset or saves a web link.
- For browser capture with tags, folders, signed-in downloads and site rules, see [Capture from the browser](../import/browser.md).

## Within library

Dragging assets **inside** Curio onto a library folder (sidebar, Pinned or subfolder card) depends on where the drag starts:

| Drag starts in | Disk effect (`files/` hard links) | Library effect |
|---|---|---|
| **A library folder** | Managed file or location hard link moves into the target folder's directory | **Moves** assets out of the source folder (and shown subfolders) into the target folder |
| **All**, **Favorites**, **Tag**, **Smart folder** or a location | Creates a hard link (or copy across drives) in the target folder's directory; location original stays untouched | **Links** the asset into the target folder while keeping existing memberships |
| **Trash** | Moves file out of `files/.trash/` into `<folder>/` | **Restores** assets into that target folder only |

Assets dropped onto a [group made by hand](grouped-files.md#add-to-a-group) join it.

A grouped file dragged from the Inspector's **Files** onto a folder or a **Full** location is always copied there with the metadata it had of its own, and the original stays in its group.

In a [browser on another device](../libraries/sharing.md) dragging never moves files of a location, and locations take no drops.

## Modifiers

Hold a key **before releasing** to choose what a drop onto a folder does. The keys are those of the system's file manager:

| Effect | Windows | Linux | macOS |
|---|---|---|---|
| **Copy**: Creates independent copies with their own bytes on disk and copied metadata (tags, rating, notes and custom fields). Indexed location assets become new managed copies. | ++ctrl++ | ++ctrl++ | ++option++ |
| **Move**: Takes the assets out of the folder they were dragged from, or out of every other folder when dragged from **All**, a tag, search or smart folder. From a **Full** location, moves the files into `files/<folder>/` after confirmation (across drives: verified copy, then original to OS Recycle Bin or Trash, or deleted where its drive has neither). Assets of a **Read** or **Edit** location are linked instead. | ++shift++ | ++shift++ | ++command++ |
| **Link**: Adds the assets to the target folder while keeping them in their current folder. | ++alt++ or ++ctrl+shift++ | ++ctrl+shift++ | ++command+option++ |

Without a key, the default behavior above applies: a location acts like another drive, so its files stay in place unless moved with the key for **Move**. See [Sidebar drops](#sidebar-drops) for drops onto a location.

### Between windows

- **Into another library's window**: Files copy into the destination library along with their tags and notes. On Windows, hold ++shift++ to move the assets instead, as with [**Move to another library**](../libraries/transfers.md#between-libraries).
- **Into a Curio plugin window**: Delivered to the plugin page via [`plugin.drop`](../../plugins/hooks/interaction.md#plugin-drop) with cursor coordinates. Dragging desktop files onto a plugin window imports unknown files first and hands the resulting assets to the page.

## Sidebar drops

- **Onto All**: From a folder, removes the dragged assets from that folder (and any shown subfolders), moving managed files back to the library root when they belong to no other folder. From **Trash**, restores the assets. From a **Full** location, moves them into the library root after confirmation.
- **Onto Uncategorized**: Removes the dragged assets from every folder they belong to, moving managed files to the library root (or moves **Full** location files into the library root).
- **Onto a tag** (sidebar or Tag Manager): Adds that tag to all dragged assets without touching files on disk (*Tag N items \<tag\>*).
- **Onto a Pinned folder**: Behaves identically to dropping onto that folder in the **Folders** tree.
- **Onto Trash**: When dragged from a folder while the asset belongs to other folders too, trashes only that folder's entry. Otherwise moves the whole asset to **Trash**.
- **Onto a Full location or subdirectory** (sidebar or subfolder card): Copies the files into that directory on disk, where each becomes a new asset with the metadata of its original. With the key for [**Move**](#modifiers), managed assets and those of another **Full** location move there instead. Dragged within one location, assets move, or are copied with the key for **Copy**. Locations with **Read** or **Edit** access do not accept drops.
- **Cross-moving folders**: Drag a subdirectory within a **Full** location to move it on disk, or onto another **Full** location to copy it there with everything in it except assets in the Trash. The key for [**Move**](#modifiers) moves it to the other location. Drag a location subdirectory onto **Folders** (or a folder) to mirror its full tree into library folders, with the files linked in place. From a **Full** location, the key for **Move** moves them into managed storage. Drag a library folder onto a **Full** location or subdirectory to create the matching directory tree on disk with copies of its files, or to move them there with the key for **Move**.

## Drag out

Drag any selection out of Curio's grid, or the preview in the Inspector, onto the OS file manager, Photoshop, Blender, Figma, Discord or any desktop application:

- Curio starts a native OS file drag referencing the original file paths on disk.
- When Curio covers the whole screen, switch to the receiving window with ++alt+tab++ while holding the mouse button.
- The receiving program decides whether to open, import or copy the files. Curio offers copy semantics so external apps do not delete managed files unexpectedly.
- Dragged out and back onto the same Curio window, the assets are dropped as if they had never left it.

## Drop preview

- While dragging inside Curio, an accent highlight marks valid drop targets. Dragging assets onto a folder shows no floating label unless a key for **Copy**, **Move** or **Link** is held; other targets (such as tags, Trash, **All** or locations) show a floating pill naming the operation.
- When a copy drop hits filename collisions in the target folder, Curio asks once for the whole drop: **Keep both**, **Replace** (replaces the existing file's bytes while keeping its tags, notes and folders; old bytes go to the OS Recycle Bin or Trash) or **Skip**.
- An asset in multiple folders has one hard link per folder under `<library>.curio/files/`. Editing, rotating or replacing the file updates every folder automatically without duplicating storage space.
