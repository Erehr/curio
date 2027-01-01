# Duplicates

Open **Find duplicates** from **Main menu › Find duplicates** or by right-clicking a selection and choosing **Find duplicates**. The tool finds exact byte duplicates and visually, audibly or structurally similar assets.

<figure class="curio-shot" markdown>
![Curio Find duplicates window showing exact identical file groups and visually similar image matches](../../assets/screenshots/duplicates.png)
<figcaption>Find duplicates comparing exact BLAKE3 hashes alongside perceptual image similarity, keep rules and space-reclaim estimates.</figcaption>
</figure>

## Scope

Choose what to scan in the left column of the **Duplicates** window:

| Scope | What is scanned |
|---|---|
| **Library** | Every non-trashed asset in the library compared against every other. |
| **Current folder** | The active folder view in the main window, including its subfolders, search and filters. |
| **Selected** | The assets selected when the Duplicates window opened (chosen automatically from a multi-selection). |
| **Choose folder** | Any library folder and its subfolders picked from the folder picker. |

Assets in **Trash**, companion files grouped inside another asset and missing or offline files are excluded and counted in the summary.

## Compare mode

- **Each other**: Finds duplicates only among the assets inside the chosen scope.
- **Library**: Compares assets in the chosen scope against the entire library, returning only groups that contain at least one asset from that scope.

## Match methods

Turn on any combination of Curio's six comparison methods:

| Method | How it compares | Scope |
|---|---|---|
| **Identical assets** | Full BLAKE3 hash for files sharing an exact byte size | **Finds:** Exact byte-for-byte copies under any filename or extension. Copies with different [grouped files](../organize/grouped-files.md) are labeled **Same main file, different grouped files** and left out of **Trash duplicates** until they are checked in the list.<br>**Skips:** Re-encoded or edited copies. |
| **Similar images** | Perceptual thumbnail fingerprint (DCT hash, gradient hash and quarter-color balance) | **Finds:** Resized, recompressed and format-converted images.<br>**Skips:** Crops, rotations, mirrors, recolored edits or different aspect ratios. |
| **Similar thumbnails** | Perceptual thumbnail fingerprint across all formats (images, videos, books, comics, PDFs, fonts, 3D models, archives and links) | **Finds:** Copies, re-encodes or editions sharing a matching thumbnail. Restricts to matching file extensions by default (**Same file extension only**).<br>**Skips:** Crops, rotations, mirrors, recolored edits or assets without thumbnails. |
| **Similar videos** | Six sampled frames spread across the clip (requires FFmpeg) | **Finds:** Same clip at different resolutions, bitrates or containers.<br>**Skips:** Heavily trimmed or re-edited cuts. |
| **Similar audio** | Acoustic fingerprint of the first minute from audio onset (requires FFmpeg) | **Finds:** Same recording at different bitrates, formats or loudness.<br>**Skips:** Recordings starting at a different offset or live takes. |
| **Same archive** | CRC-32 and uncompressed size of every entry inside ZIP, CBZ, EPUB, 7z or CB7 | **Finds:** Repacked or renamed archives, or archives differing by a few entries.<br>**Skips:** Archives whose inner images were recompressed (use *Similar thumbnails* instead). |

!!! warning "Only *Identical assets* proves byte equality"
    Perceptual methods show candidates for review. Curio never removes similar assets unless their group is included.

Curio caches hashes and fingerprints in SQLite and invalidates them only when a file or thumbnail changes, so repeat scans finish faster.

## Thresholds and filters

- Each similarity method has its own **Similarity** threshold slider.
- Under **Similar thumbnails**, leave **Same file extension only** checked to avoid matching different formats (such as `.cbz` against `.epub`), or uncheck it to compare thumbnails across formats.
- Set **Skip files under** (in **KB** or **MB**) to ignore files below a minimum size.
- Set **Max size difference** (in **KB**, **MB**, or **%** of the larger file) to ignore similarity matches whose file sizes differ by more than that margin (for example, static vs animated galleries sharing a cover). Leave blank to allow any size difference.
- Pictures without thumbnails yet are listed as omitted. Run the scan again once background thumbnailing finishes.

## Review groups

Every member in a group matches every other member. Curio avoids transitive chaining so unrelated assets do not merge through an intermediate bridge. Each group is labeled with how it matched (**Identical**, **Image % similar**, **Thumbnail % similar**, **Video % similar**, **Audio % similar**, or **% shared files**).

- **Details & comparison**: Click a group to inspect its members alongside a **Preview**, **Side by side**, **Slider** or **Difference** view. When comparing two supported archives (ZIP, CBZ, EPUB, 7z or CB7), switch to **Contents** to inspect byte-identical (`CRC-32 + size`) and differing entries between the kept copy and the compared copy.
- **Member properties & quick open**: The Details table shows file size alongside image resolution, video resolution and duration, audio duration and bitrate, or page count for comics, PDFs and ebooks, highlighting differences from the kept copy. Double-click any row to open that asset in a new viewer window.
- **Keep rule**: Choose an automatic rule in the toolbar (**Highest resolution**, **Largest file**, **Smallest file**, **Oldest**, **Newest**, **Highest rating**, **Managed copy**, **Linked copy** or **In folder**). Click any member's thumbnail or radio button to override the rule, or click **×** to exclude a copy from the current results.
- **Keyboard navigation**: Use ++up++ and ++down++ to move between groups and ++1++–++9++ to keep a member. Press ++ctrl+enter++ to scan or move copies to Trash and ++escape++ to close Details or the window.

## Skip

Click the **×** button on a group (or on one member in **Details**) to dismiss it from the current results without changing the library. Skipped pairs return on future scans.

## Ignore list

Click **Not duplicates** in **Details** to mark a whole group, or the button on one member of a larger group to mark it against the others. Later scans leave them apart. Use **Undo** in the notice to take it back, or the [unignore operation](../../api/operations/duplicates.md#duplicates-unignore) later. Marks are stored in the library, and the [API](../../api/operations/duplicates.md#duplicates-ignore) can set them too.

## Resolve

Click **Trash duplicates** and confirm to process every included group:

1. **Safety recheck**: Verifies the kept file exists and reads identical copies in full to check that they still match byte-for-byte, together with every file grouped into them. Changed copies are skipped and reported. Large files take a while to read.
2. **Metadata merge**: When **Combine metadata** is on, Curio copies missing tags, folders, ratings, notes, source URLs and empty user fields onto the kept asset. Existing values and file-extracted metadata stay untouched.
3. **Copy suffix cleanup**: When **Strip copy suffix** is on and the kept file is in managed storage, Curio renames it to a removed copy's filename if stripping a trailing copy suffix (` (2)`, ` #2`, ` - 2`, `_2`) matches that removed copy.
4. **Trash**: Moves non-kept copies to Curio's **Trash** (recoverable with **Restore**). In managed `files/` storage, folders that held removed copies receive hard links to the kept copy and space is freed when Trash is emptied. Linked location originals stay on disk.
