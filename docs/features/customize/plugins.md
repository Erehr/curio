# Plugins

Open **Settings › Plugins** to manage built-in format families, add external plugins, adjust permissions, configure CLI tools and rescan metadata or thumbnails.

<figure class="curio-shot" markdown>
![Curio Settings Plugins page, Downloaders tab, with the Downloader plugin expanded to show its permissions](../../assets/screenshots/cutout-plugins.png)
<figcaption>Settings › Plugins with per-library toggles, and the permissions of the Downloader plugin.</figcaption>
</figure>

## Plugin types

**Settings › Plugins** groups entries into six tabs: **Formats**, **Widgets**, **Windows**, **Views**, **Downloaders** and **Tools**. Plugins that only add actions are under **Windows**:

- **Built-in format plugins** (badged **core**): Ship inside Curio for images, RAW, video, audio, fonts, documents, code, design projects, books, PDFs, comics, 3D models, links and archives. They are always on.
- **Optional Curio plugins** ([**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins)):
    - **AI search** (`curio.ai-search`): finds assets by what they show and by the meaning of their texts, with a local model.
    - **Map** (`curio.map`): shows photos on a world map, also without internet.
    - **Editor** (`curio.editor`): light, color, crop, masks and presets for a picture.
    - **Converter** (`curio.converter`): JPG, PNG, WebP and AVIF, or smaller files in the same format.
    - **Upscaler** (`curio.upscaler`): enlarges pictures with local models.
    - **AI generation** (`curio.ai-generated`): prompts, LoRAs and model files. See [AI metadata](../viewer/ai.md).
    - **Book Metadata** (`curio.book-metadata`): online details and covers for EPUB files.
    - **Downloader** (`curio.downloader`): videos and galleries with `yt-dlp` and `gallery-dl`.
- **Third-party & custom plugins**: Any folder containing a valid `plugin.json` manifest, including starter templates created with **New example plugin**.

## Add plugins

- **From a ZIP file**: Click **Add plugin › From ZIP file** in **Settings › Plugins**. If the file has several plugins, choose which ones to add. Curio unpacks them into its app plugins folder, so the ZIP file isn't needed afterwards. To update a plugin, add its newer ZIP file: its settings, data and permissions stay. If the same plugin was added from a folder, that folder is unlinked.
- **From a folder**: Click **Add plugin › From folder** and choose the plugin directory itself (it must contain `plugin.json` directly). Curio uses it where it is, which suits plugins in development.
- **In every library**: Either way the plugin is on in every library, with the permissions it asks for.
- **App-level & per-library folders**: Plugins can also be placed in Curio's app plugins folder (`%APPDATA%\Curio\plugins` on Windows, `~/.local/share/Curio/plugins` on Linux, `~/Library/Application Support/Curio/plugins` on macOS) or inside a library's `<Library>.curio/plugins/` folder, which has to be created when needed.
- **On a phone**: The Android app adds plugins [from ZIP files](../libraries/android.md#plugins).
- **Automatic cleanup**: When an externally added plugin folder is moved, renamed or deleted from disk, Curio removes its stale entry on open or reload.

## Permissions

- **Per-library enablement**: Added plugins and those in the app plugins folder start on in every library. Toggle any plugin on or off for the active library, which keeps the choice. Expand a plugin row to turn individual permissions on or off (`metadata.read`, `metadata.write`, `organize`, `files.read`, `files.write`, `files.outside`, `ui`, `exec`, `network`, `cookies`).
- **Per-computer approval**: Plugins stored inside a `.curio` library folder wait for explicit approval on each new computer before running pages or programs. See [Permissions and isolation](../../plugins/start/permissions.md).
- **Plugin settings**: If a plugin includes its own settings page, expanding its row in **Settings › Plugins** embeds that panel inline.

## Use plugins

Enabled plugins add their features to the matching areas of Curio:

- **Widgets**: Appear in the Inspector or Library sidebar for matching asset types and extensions. Move or pin them in **Edit layout**.
- **Views**: Appear in the Library sidebar alongside built-in views and Tag manager. Move or remove them in **Edit layout**.
- **Windows & actions**: Open from the **Plugins** menu, the **Item menu**, the toolbar or their shortcuts in **Settings › Shortcuts**.

## Conflicts & tools

- **Format overrides**: When two active plugins register the same extension, the overridden plugin's details show which plugin currently handles those extensions.
- **External tools**: Open the **Tools** tab in **Settings › Plugins** to check whether Curio found `ffmpeg`, `ffprobe`, `yt-dlp`, `gallery-dl`, `exiftool`, `magick` and `7z` on the `PATH`. Each row lists dependent plugins, a **Download** link if missing, a **Choose** button for a custom path and an **Auto-detect** reset button. **Downloader** can also download `yt-dlp` and `gallery-dl` for itself: open it under **Downloaders** and use **Download**, **Update** and **Remove**. Curio looks for new versions only when **Update** is pressed.
- **Dependencies & API version**: If a plugin needs another plugin or an unsupported API version, Curio marks it with an **Issue** badge and keeps it inactive until resolved.

## Rescan

After adding a format plugin to a library that has files for it already:

- Expand the plugin row in **Settings › Plugins** and click **Rescan missing** (reads only files missing values or thumbnails) or **Rescan all** (rebuilds thumbnails and re-extracts metadata for matching files).
- Failed reads can also be checked, and individual fields rescanned, in **Settings › Fields**.

## Reload & remove

- **Reload**: Click the **Reload** icon in **Settings › Plugins** after editing `plugin.json`, HTML pages or scripts during development.
- **Disable**: Turning a plugin off hides its widgets, views, formats and actions without deleting library data or saved plugin data.
- **Remove plugin**: A plugin added from a folder is only unlinked, and its files stay. One in the app plugins folder, such as a plugin from a ZIP file, is deleted. In both cases the files it keeps in Curio, such as downloaded models, are deleted.
- **Retained data**: Private plugin data stays in SQLite while a plugin is disabled. To inspect or remove values extracted by a disabled plugin, click **Clean up** in **Settings › Fields** (or use the [Fields API](../../api/operations/field.md#field-cleanup)).
