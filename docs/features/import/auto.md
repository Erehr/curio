# Auto-Import

**Auto-Import** (**Settings › Auto-Import**) watches disk folders you choose and moves or copies new files into the active library. It files, tags, rates and annotates each asset according to your folder options and ordered rules. Auto-Import settings are stored **per library**.

<figure class="curio-shot" markdown>
![Curio Settings Auto-Import page showing watched folders, override options and an ordered import rule](../../assets/screenshots/cutout-auto-import.png)
<figcaption>Auto-Import configured with a watched screenshots folder, destination and file-type options, and an ordered filing rule.</figcaption>
</figure>

## Watched folders

1. Open **Settings › Auto-Import** and turn on **Auto-import service**.
2. Click **Add folder** and choose the directory on disk.
3. Give the folder a **Name**, choose its **Action** (**Move into library**, **Copy, move originals to `.imported`**, or **Copy, move originals to Recycle Bin**), and add any **Options** you want to override (**Destination**, **Tags**, **Subfolders**, **File types**, **Ignore**, **Schedule** or **Import delay**).
4. Add optional **Rules**, then switch the watched folder on. Changes save automatically. Use the play button on a folder row to check it immediately on demand.

By default, a watched folder moves files into the library with no destination folder, flattens subfolders, accepts all supported file types and checks live.

!!! note "Folders that cannot be watched"
    For safety, Curio refuses to watch whole drives and memory cards, your user home folder (or any parent folder containing it), OS system directories, the current `.curio` library folder or any other `.curio` library folder.

A folder inside one of the library's [locations](../libraries/locations.md) isn't watched either, as the library has its files already. A watched folder that contains a location leaves that location's files in place and imports the rest. Watched folders set to **Copy, leave originals in place** aren't affected.

## Subfolder modes

Choose how each watched folder handles files inside subdirectories:

| Subfolder mode | Behavior |
|---|---|
| **Ignore** | Imports only files directly inside the top level of the watched folder and skips subdirectories. |
| **Flatten** | Scans all subdirectories and imports every matching file into one destination folder. |
| **Mirror as folders** | Recreates the subdirectory tree as Curio folders under the chosen destination folder, reusing existing folders of the same name. |
| **Existing folders only** | Imports only files whose top-level subdirectory name already matches a folder in the library; files in unmatched subdirectories stay untouched on disk. |

## Filters & ignores

- **File types**: Optional comma-separated list of extensions (for example `png, jpg, webp, mp4`). Leave blank to accept every supported file type.
- **Ignore**: Glob patterns for files or paths to skip (for example `*.txt, temp_*, raw/**`). Empty files, partial browser downloads, temporary or system files, shortcuts, hidden folders, `.imported` and other `.curio` libraries are always ignored.
- **Grouped companions**: When a file arrives with grouped companions (such as a Live Photo `.mov`, `.aae` edits, `.xmp` sidecar or AI model preview), Curio imports them together as one grouped asset. This happens even if **File types** lists only the primary extension. Companions follow the same after-import action as their primary file. A companion still being written holds back the whole asset until settled, and a lone sidecar without its primary file stays untouched.

## Rules

Each watched folder can hold an ordered list of **Rules** evaluated top to bottom against each discovered file. Click **Add rule** or click an existing rule row to open the rule editor, and use the up and down buttons to reorder rules.

When a file arrives, Curio resolves its destination and metadata in three steps:

1. Start with the watched folder's default **Destination** and **Tags** (or unfiled and untagged if none are set).
2. Run matching rules from top to bottom. A later rule's **Move to folder** replaces an earlier folder, while **Add tags** combines tags across all matching rules. **Skip file** cancels import of that file, and **Stop after this rule** halts later rules.
3. If **Subfolders** is set to **Mirror as folders**, create the mirrored subdirectory tree underneath whichever destination folder step 2 selected.

Each rule matches either **all** or **any** of its conditions:

| Condition field | Supported operators | Notes |
|---|---|---|
| **Base name**, **File name**, **Extension**, **Subfolder path**, **Full path** | `contains`, `does not contain`, `is`, `is not`, `starts with`, `ends with`, `matches regex`, `does not match regex` | Case-insensitive text matching. Regex accepts a bare pattern (case-insensitive) or `/pattern/flags`; invalid regexes never match. *Subfolder path is* empty matches files directly in the watched root. |
| **File size**, **Width (px)**, **Height (px)**, **Age (days)** | `>`, `≥`, `<`, `≤`, `=` | File size accepts bytes or units (`50KB`, `2.5MB`, `1GB`). |

A condition with an empty value is ignored (except *Subfolder path is* empty), and a rule with no complete condition never matches.

## Rule actions

In the rule editor, check **Skip file** or add any combination of actions:

- **Move to folder**: Overrides the watched folder's default **Destination** or an earlier matching rule.
- **Add tags**: Appends tags to the watched folder's defaults and earlier matching rules.
- **Set rating**: Assigns a `0`–`5` star rating.
- **Set note**: Sets annotation text on the imported asset.

## Action

Choose how Curio brings each file into managed storage:

| Action | Behavior |
|---|---|
| **Move into library** | Moves the file directly into the library (instant rename on the same drive, copy and remove across drives) and prunes empty source subfolders. |
| **Copy, move originals to `.imported`** | Copies the file into the library, then moves the original into a `.imported` subdirectory beside the watched folder while keeping its relative subfolder structure. |
| **Copy, move originals to Recycle Bin** | Copies the file into the library, verifies the original did not change and the copy matches byte for byte, then sends the original to the OS Recycle Bin or Trash. |
| **Copy, leave originals in place** | Copies the file and leaves the original untouched. Offered only to folders set to it in an earlier version. |

To index files without moving or copying them, add the folder as a [Location](../libraries/locations.md) instead. To have new assets of one library go to another, or photos from a phone, use [Auto-Transfer](../libraries/auto-transfer.md).

## Schedule & import delay

Each watched folder can override how often Curio checks it and how long new files must sit untouched before importing:

- **Schedule**:
  - **Live** (default): Checks continuously every few seconds, throttled on large trees to stay within `5%` of elapsed wall time.
  - **Every 5 minutes / 15 minutes / 30 minutes / hour / 6 hours / day**: Runs on a fixed interval whose last-run time is persisted per library across restarts. Useful for NAS shares, sleeping drives or batched output folders.
  - **When connected**: Lightweight availability check without walking the folder while mounted. Runs once when the drive or network share connects (or when the library opens while already connected), then stays quiet until it disconnects and returns. Shows as **Disconnected** instead of an error while unmounted.
  - **Manual only**: Never runs automatically; imports only when you click **Check folder now** on the watch row or trigger it with a **Run Auto-Import** [Action](../organize/actions.md).
- **Import delay**: Optional wait (`1 minute` to `1 day`) from when Curio first sees a file unchanged before importing it, giving you time to inspect, rename or delete files in folders like Downloads or Screenshots. Clicking **Check folder now** bypasses the configured import delay while keeping the safety settle check.

## Settling & approval

- **Settle check**: A file must stay unchanged for at least `2.5` seconds (or the configured **Import delay**) and unlocked before Curio imports it. This prevents half-written downloads or exports from importing too early. When a scheduled, reconnect or manual pass discovers new files, Curio automatically schedules a short follow-up pass once they settle instead of waiting for the next interval.
- **Library lifetime**: Auto-Import runs only while the library is open in a window or background holder. A [server](../libraries/server.md#commands) keeps its libraries open all the time. On a phone it runs while the app is [open or kept running](../libraries/android.md#in-the-background), and [needs access to all files](../libraries/android.md#import-new-files-automatically).

!!! note "Per-computer approval"
    Auto-Import watches live inside the `.curio` library database, so moving a library to another computer could otherwise trigger unexpected disk moves on the new machine. Watches created on this computer run immediately, while watches brought from another computer start paused with an **Allow** button until you approve them. Changing a watch's folder path, subfolder mode, file types, ignore patterns or after-import action requires approval on this computer again.
