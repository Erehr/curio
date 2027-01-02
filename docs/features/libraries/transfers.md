# Transfers

Move files between managed storage and indexed locations, or transfer assets between separate libraries, while keeping metadata intact.

## Into the library

Select one or more linked-in-place assets, right-click and open the **Storage** submenu:

- **Copy into the library**: Copies the file into `<library>.curio/files/` (in the asset's first folder, or at the top level if unfiled) and switches the asset to managed storage. The original stays untouched in its location, and Curio remembers it so future scans do not re-index it as a duplicate.
- **Move into the library**: Moves the original file out of its location into `<library>.curio/files/` and switches the asset to managed storage. This option appears only when at least one selected linked asset belongs to a location set to **Full**. Curio asks for confirmation before moving.

Bring in an entire location or any subdirectory inside it at once by right-clicking it in the **Locations** sidebar section and choosing **Copy into the library** or, for a location with **Full** access, **Move into the library**. Curio creates a library folder named after the location or subdirectory, with the same subfolders in it, or uses an existing folder with that name. Assets also stay in the library folders they are in already.

An entire location is removed from the library once all of its assets are in managed storage:

- **After a copy**, the originals stay on disk, where Curio no longer tracks them. The copies take up space of their own.
- **After a move**, its empty subdirectories are deleted, while the location's own directory stays, along with any files Curio didn't show.
- **The location stays** when some of its assets are in the Trash or couldn't be brought in, such as missing files.

!!! note "Eagle locations use hard links on the same drive"
    When **Copy into the library** is run on assets from an Eagle `.library` added as a location, Curio uses hard links whenever the Eagle library and the `.curio` library share a volume, taking no extra disk space. The assets keep the library folders they are in, as an Eagle library's directories hold one asset each.

## To a folder on disk

Right-click selected assets and choose **Storage › Move to folder on disk**. Use this to move managed files into an indexed location or move linked files between disk directories.

Pick a destination folder inside one of the library's existing locations. The destination cannot sit outside the locations or inside a location set to **Read**:

- **Managed assets**: The file leaves `<library>.curio/files/` and moves to the chosen disk folder, and the asset becomes linked in place. It keeps all of its library folders, and its entries in `files/` become links to the moved file.
- **Linked assets**: Moving between disk directories requires both the source and destination locations to be set to **Full**.

### Safe moves

Curio journals every storage move in the database before touching files on disk:

- **Same drive**: Curio performs an atomic rename and never overwrites an existing file.
- **Across drives**: Curio copies the file to the destination, verifies the copy, updates the database record and then sends the original to the OS Recycle Bin or Trash. Where the original's drive has neither, as with network shares and some removable drives, Curio deletes the original. Moving a folder of a location also takes along assets in the Trash and files Curio doesn't show. Links and libraries inside the folder stay where they are, and Curio names them.
- **Crash recovery**: If Curio crashes or power fails mid-move, the next open inspects the journal and completes or rolls back the operation.
- **Drive unplugged mid-move**: Files already copied and verified have moved. The rest stay where they were and don't join the library folder they were on their way to. Once the drive is back, Curio removes the originals of the moved files and any unfinished copy. Repeat the move for the rest.

## Between libraries

Transfer assets between two Curio libraries in three ways, or transfer new ones automatically with [Auto-Transfer](auto-transfer.md):

1. **Context menu (no second window needed)**: Select assets (or right-click a folder in the sidebar) and choose **Copy to another library › `<Library>`** or **Move to another library › `<Library>`**. [Network libraries](#to-and-from-another-computer) are in the same list.
2. **Drag and drop between windows**: Open both libraries side by side and drag assets from one window onto the other window or onto a sidebar folder. They are copied. On Windows, hold ++shift++ to move them.
3. **Copy and paste across windows**: Press ++ctrl+c++ on assets in one library window, switch to the second window and press ++ctrl+v++.

When assets move to another library, Curio copies each file into the destination library, verifies the copy's size and content hash, and only then removes the moved items (and moved folders) from the source library rather than leaving them in the source library's Trash. Managed source copies go to the OS Recycle Bin and empty folder directories are pruned; linked source files on disk are left untouched.

An asset stays in the source library, and Curio says why, when:

- The destination has no matching field for a value set by hand. Curio names the fields and asks whether to move the asset without those values.
- The destination already indexes the same file and its notes, rating, source URL or field values differ.
- The asset, its grouped files or its folder changed during the move. The destination then has a copy from before the change.

When copying or moving a folder from the sidebar, the destination library receives that folder (at its top level) together with its subfolder tree, folder color, icon, automatic tags, custom cover and items. Existing folders of the same name are reused: they keep their own color, icon, automatic tags and cover, and get those they don't have. Assets already in them aren't tagged. When moving a folder, items that also belong to another folder outside the moved tree stay in that other folder instead of being removed from the source library. A folder stays while it still holds anything, or when the destination folder doesn't have all of its color, icon, automatic tags and cover afterwards.

### Destination storage

| Where the transferred file lives | What the receiving library does |
|---|---|
| Inside the source library's managed store (`.curio` or `.library`) | Copies the file into the receiving library's `files/` folder because that file belongs to the source library |
| Inside an external disk folder (indexed location) | Links the file in place in the receiving library unless it was copied explicitly |

If the destination library is open in another window, Curio sends the transfer directly to that window. If the destination library is closed, Curio acquires its lock temporarily to write the incoming records and then releases it. Thumbnails for the newly arrived assets are generated the next time that library opens.

### To and from another computer

**Copy to another library** and **Move to another library** also list the added [network libraries](sharing.md#open-a-library-of-another-computer), marked with a network icon and the name of their computer. In a window on a network library they list local libraries, to bring assets to this computer. Between two network libraries it works as well: when both are on one computer, that computer does it by itself, otherwise the files pass through this one, which doesn't need room for them.

<figure class="curio-shot" markdown>
![Menu of three selected photos with Copy to another library open, listing three libraries of Studio PC](../../assets/screenshots/copy-to-library.png)
<figcaption>Copy to another library with three network libraries of one computer.</figcaption>
</figure>

The transfer goes on in the background, and a notice shows how far it is:

- If a connection is lost, it waits and goes on once the other computer can be reached.
- If Curio is closed, it goes on the next time Curio runs. On a phone it goes on [while the app is open](android.md#in-the-background).
- **Stop** ends it. What arrived stays there, the rest stays where it was, and Curio says how much arrived.

Every file is checked against its original on arrival, also when copying. An original is removed only once the other library confirms that it has the asset with all its files and the thumbnails chosen for them, and a folder only once it is there with its cover, color, icon and automatic tags. Whatever is missing there keeps its original, and the result names it. Originals moved out of a network library are in the trash there, since another device can't delete for good.

The questions are the same as between two libraries of this computer. Two things differ:

- Files are always copied into the receiving library, because the other computer can't use a file where it lies.
- An asset counts as already there when the library has a file of the same name and content.

Both computers need a Curio that can do this. If the other one is older, Curio asks for an update.

Assets dragged from a window of a local library onto a window of a network library, or copied and pasted there, arrive with their details too. To bring assets the other way, use the menu.

## Preserved metadata

What travels with an asset depends on whether the transfer stays inside one library or crosses into another library:

| Metadata / structure | Within one library (storage transfer) | Between two libraries |
|---|---|---|
| Tags, rating, favorite, explicit, notes, source URL, display name | Preserved (same asset record) | Copied automatically (cached for `1` hour during drag-and-drop or copy-paste) |
| Custom fields | Preserved | Copied for every enabled field with the same `key` and a type that can hold the value |
| Library folder membership | Preserved; **Copy into the library** or **Move into the library** into a specific folder also adds the asset to that folder | Recreated when copying or moving folders from the sidebar (`folder.copyToLibrary` / `folder.moveToLibrary`); item-only transfers land unfiled unless dropped onto a folder in the second window |
| Grouped companion files | Moved or copied alongside their primary asset, keeping their stem-aligned names | Sent with the primary asset and grouped again on arrival. Each keeps the notes, rating, tags and field values it gets back when split off |
| Bookmarks, reading positions and saved model views | Preserved | Copied by **Copy to another library** and **Move to another library** |
| Chosen thumbnails and folder covers | Preserved | Copied |
| Data kept by third-party plugins | Preserved | Not copied |

!!! note "Sidecar metadata fallback after an hour"
    OS drag-and-drop and clipboards carry only file paths, so Curio caches outgoing asset metadata for `1` hour for the receiving window to apply. If an Eagle `.library` file arrives after an hour, or was dragged directly from a file manager, Curio falls back to the metadata stored beside it.

## Conflicts & limits

Transfers run safety checks before modifying any files:

- **Access restrictions**: Moving a linked file out of its location (**Move into the library** or **Move to folder on disk**) is refused if the source location is **Read** or **Edit**. Switch the location to **Full** first, or use **Copy into the library**. Moving files into a **Read** or **Edit** location is also refused.
- **Trashed assets**: Storage transfers skip assets in the Trash and report them in the outcome notice. Restore them first before changing their storage mode.
- **Name conflicts**: If the destination directory already has a file with the same name, or a name needed by a grouped companion file, Curio appends a number using the **Duplicate names** style (`(2)`, `#2` or `- 2`) instead of overwriting anything.
- **Deleted originals**: When a linked file was deleted but a library folder still holds the asset's link or copy, **Copy into the library** keeps that file as the asset's own. If its folders hold different versions, nothing changes and Curio reports the file as missing.
- **Missing or offline files**: Missing or offline source files cannot be transferred between libraries and are reported as errors. If a destination library folder no longer exists on disk, a cross-library transfer stops before changing the source library.
- **Partial group failures**: If a primary asset moves while a companion is locked or missing, the companion stays in place and remains grouped with the asset. Curio reports the failure in an error toast.

## Related

- [Copied files and indexed locations](storage.md): How managed storage and hard links work.
- [Add and manage locations](locations.md): Configuring **Read**, **Edit** and **Full** access.
- [Libraries in multiple windows](windows.md): Working with two library windows side by side.
- [Other devices](sharing.md): Using libraries of another computer.
- [Auto-Transfer](auto-transfer.md): Transfer new assets automatically.
- [Transfer, export and remove API](../../api/operations/item-lifecycle.md): `item.copyToLibrary`, `item.moveToLibrary`, `folder.copyToLibrary` and `folder.moveToLibrary`.
