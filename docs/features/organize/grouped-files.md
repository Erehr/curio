# Grouped files

Files that belong together can be **one asset** in Curio. Examples include Live Photos with motion clips, RAW + JPEG camera pairs, `.xmp` or `.aae` sidecars and 3D models with material or buffer files. AI model weights can also be grouped with previews and metadata, and several versions combined by hand.

## Manual grouping

Select two or more assets in the grid, right-click the one to use as primary and choose **Group as one item**:

- The primary asset holds the other selected assets as grouped **members**.
- The primary asset takes on the combined tags, folders, notes, ratings and custom fields that it lacked. Each member keeps its original file on disk and remembers its prior metadata so splitting later restores it.
- Grouped assets show a stack badge in the grid and list all members in the Inspector **Files** widget.
- Search finds a group by the names of all files grouped by hand, and so do smart folders where the name **contains** a text.

### Add to a group

- Drag assets onto a group made by hand in the grid, list or Spectrum. The group is outlined while it can take them.
- Or select the group together with other assets, right-click any of them and choose **Add to group**.

Adding one group made by hand to another merges them. The group dropped on or right-clicked keeps its main file. Files from different locations can't share a group, and groups made by a rule don't take dropped assets.

**Undo** in the notice takes the files out again. Tags, folders and notes the group took over from them stay.

### Change the main file

**Set as main** beside a manually grouped member in the **Files** widget makes it the file the asset is shown with, such as an edited version of a photo. It takes over the tags, folders, rating, notes and custom fields, and the former main file becomes a member. No file is changed or renamed.

It isn't offered for members grouped by a rule, such as the RAW file of a photo or a sidecar, or for assets whose thumbnail comes from a grouped preview.

## Stepping

When a manually grouped asset is opened in the viewer:

- Use the arrows of the viewer's file switcher to step between the primary file and any manually grouped member without leaving the asset.
- Click the switcher's counter for the list of files, or use the Inspector **Files** widget. Clicking a file shows it.
- In the grid, double-clicking a file in the **Files** widget opens the asset at that file.
- Each member opens in the viewer for its own file type, such as stepping from a finished PNG to a layered PSD or reference sketch.
- Companion files grouped by automatic rules (such as `.xmp` sidecars or `.mtl` materials) stay attached in the background instead of appearing in the viewer carousel. Viewers use them only where relevant, such as Live Photo playback or RAW + JPEG switching.

## Built-in rules

Curio includes built-in grouping rules in every library:

| Rule | Primaries → Companions | Behavior |
|---|---|---|
| **Live Photo** | `.heic`, `.jpg`, `.jpeg` → `{stem}.mov` (verified by matching Live Photo metadata) | Plays motion video on hover and in the viewer while keeping photo and video together on disk. |
| **Apple edits** | Photos → `{stem}.aae` | Keeps the edits made in Apple Photos with the photo. |
| **XMP sidecars** | Images and RAW → `{stem}.xmp`, `{name}.xmp` | Keeps Lightroom and Adobe Bridge metadata sidecars attached to the asset. |
| **RAW + JPEG** | Per library: **Off**, **Show JPEG** or **Show RAW** | Pairs matching camera RAW + JPEG files in the same directory so they appear once in the grid and toggle in the viewer. |

## Plugin rules

Curio's 3D models and plugins declare companion rules using filename patterns based on the primary file's name (see [Companion file rules](../../plugins/contributions/companions.md)):

- **3D models** (built in): Pairs `.obj` with `{stem}.mtl` (materials) and `.gltf` with `{stem}.bin` (buffers).
- **AI generation plugin**: Pairs `.safetensors`, `.ckpt` and `.pt` model weights with `{stem}.preview.png`, `{stem}.png` or `{stem}.jpg` as the cover thumbnail. Also pairs them with `{stem}.civitai.info` or `{stem}.json` metadata files.
- Third-party plugins can register their own companion rules and optionally mark a companion image as the asset cover.

## Library rules

Open **Settings › Grouped files** (scoped to the active library):

- Switch **RAW + JPEG** between **Off**, **Show JPEG** and **Show RAW**.
- Review every active rule (built-in rules, **RAW + JPEG**, enabled plugin rules and **By hand**), including the primary extensions, companion patterns and grouped file count for each rule.
- Disable a plugin in **Settings › Plugins** to stop its companion rules from running on new imports.

## Survey & apply

Changing **RAW + JPEG** or enabling a plugin does not change existing assets until grouping is run:

1. In **Settings › Grouped files**, click **Check** to preview how many ungrouped files each rule would pair (`+N` badges).
2. Click **Group existing** (or **Group N files**) to apply active rules across the library. Long runs continue in the background.
3. Click **Split all** beside a rule to separate its grouped files into standalone assets without affecting other rules.

## Split & detach

Use the Inspector **Files** widget or the asset context menu to separate grouped files:

- **Detach** (**Files** widget): Removes one member from a grouped asset and turns it back into an independent asset.
- **Split** (**Files** widget or context menu): Separates an asset into all of its individual files and restores their prior metadata. Assets split by hand are excluded from automatic rules so future scans do not regroup them.
- **Allow grouping** (context menu): Lets automatic companion rules pair a previously split asset again.
- **Forget** (**Files** widget): Removes a missing or offline member from the asset and library without deleting the primary asset. Future scans ignore it unless the file changes.

For automation and scripting, see the [Item grouping API](../../api/operations/item-grouping.md).

## File operations

Grouped files stay together in every operation:

- **Rename**: Renaming a grouped asset renames the primary file and updates matching companion filenames (`{stem}.*`) where disk access allows. The `.mtl` and `.bin` files of a 3D model keep their names, because the model refers to them by name.
- **Move and folders**: Moving a managed grouped asset between folders moves its primary and companion hard links together in `<library>.curio/files/`.
- **Trash and restore**: Trashing a grouped asset moves the primary and all members to **Trash** together. Restoring brings the whole group back.
- **Export and transfer**: Exporting files or copying and moving assets between libraries brings grouped companions along so models, Live Photos and sidecars arrive intact.
