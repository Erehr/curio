<div align="center">
  <img src="docs/assets/logo.svg" alt="Curio logo" width="76" height="76" />

# Curio

**A local-first digital asset manager.**<br>Organize images, video, audio, documents, books, fonts, 3D models, code and web links while files stay where they are expected.

![License: GNU GPL v3](https://img.shields.io/badge/license-GPL--3.0-3B9160?style=flat-square)
![Platforms](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Android-2b2f36?style=flat-square)
![Stack](https://img.shields.io/badge/stack-Rust%20%C2%B7%20SQLite%20%C2%B7%20Tauri%202%20%C2%B7%20Vue%203-2b2f36?style=flat-square)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20Curio-FF5E5B?style=flat-square&logo=ko-fi&logoColor=white)](https://ko-fi.com/erehr)

[Docs](https://erehr.github.io/curio/) · [Data Ownership](#data-ownership) · [Features](#features) · [Screenshots](#screenshots) · [API, MCP and Plugins](#api-mcp-and-plugins) · [Installation](#installation) · [Companions](#companion-repositories) · [License](#credits-and-license)

</div>

> [!WARNING]
> Curio is in early development and made mainly for personal use. Breaking changes can and will happen in any release: plugins, the API, settings and layouts may change or reset, noted in the release notes. Library data is the exception: newer versions always open older libraries and back them up before upgrading them.

![The same Curio library on a desktop monitor, in a tablet's browser and in the Android app on a phone](docs/assets/screenshots/hero.png)

---

## Data Ownership

Curio runs on a native Rust and SQLite engine with a Tauri 2 desktop window. Originals remain ordinary files that any file manager can browse, edit or back up:

- **Plain files and folders**: Index existing folders in place as **Locations** (**Read**, **Edit** or **Full** access), or copy assets into managed storage where `files/` mirrors the folder tree with real filenames and hard links.
- **Local and offline**: No account, telemetry, subscription or cloud service. Everything runs on local devices.
- **Open, inspectable metadata**: Library state lives in a standard SQLite database (`library.db`) beside the files, with scheduled backups, integrity checks and export to **JSON**, **CSV** and **`.curio.json` sidecars**.
- **Built-in portable mode**: Start with `--portable` or place a `Curio data` folder beside the executable to keep settings, plugins and relative-path libraries together on a USB drive.
- **Eagle migration**: Inspired by [Eagle](https://eagle.cool), with a built-in `.library` importer for folders, tags, ratings, notes, smart folders and files.
- **Free software under GNU GPL v3**: The application, the JavaScript/TypeScript API client and the starter plugin templates are licensed under the [GNU GPL v3](LICENSE).

---

## Features

### Libraries & Storage
- **Multiple libraries and windows**: Keep separate `.curio` libraries for design, photography, 3D or personal archives, and open multiple libraries or standalone asset windows side by side.
- **Indexed Locations**: Watch existing folders on local disks, removable drives or mounted shares with live filesystem updates, offline status tracking and root relocation.
- **Managed hard-link store**: Placing an asset in multiple library folders creates hard links inside `files/` instead of duplicating bytes on disk, backed by a crash-safe placement journal and recovery tools.
- **Transfers and backups**: Copy or move assets between indexed locations, managed storage and other libraries while keeping tags, folders, custom fields and grouped files. Schedule automatic database backups with retention limits and restore.

### Other Devices & Server
- **Sharing**: Open a library in a browser on a phone, tablet or another computer, or in Curio on another computer, over the home network or a VPN, with a sign-in for each device. Off by default.
- **Android app**: Keep libraries on the phone with its photos where they are, open those of other computers, import from folders and other apps' share sheet, add plugins, and save from a browser with the **Send to Curio** extension.
- **Offline copies**: Keep chosen assets, the catalog or a whole library on another computer or phone, and browse, read and edit it without a connection. Edits are sent later, and conflicts are listed instead of overwritten.
- **Transfers and Auto-Transfer**: Copy or move assets between devices with tags, folders and fields, each file checked on arrival, or send new photos from the phone to a library on a computer automatically, right away, after a delay or on a schedule.
- **Server**: Keep libraries on a home server or NAS without a desktop, as a Docker container or a systemd service, with watched folders, downloads, plugins and daily database backups.

### Browse, Views & Color
- **Five layouts**: Switch between **Grid**, **Masonry**, **Justified**, **List** (resizable, reorderable custom field columns and a live **Font sample** column) and **Spectrum**.
- **Spectrum color map**: Explore results arranged continuously by dominant hue and brightness on an interactive 2D color map.
- **Sorting and grouping**: Group assets by type (including plugin display types), extension, date, name, rating, size, location or any indexed custom field.
- **Quick views and Pinned**: Jump to **All**, **Favorites**, **Uncategorized**, **Untagged**, **Recently used**, **Random**, **Missing & offline** and **Trash**, or pin folders, smart folders, tags and location folders under **Pinned**.

### Search, Filters & Smart Folders
- **Prefix search and query language**: Search names, tags and notes while typing, or write structured queries with `AND`/`OR`/`NOT`, numeric and date ranges, regex (`MATCHES`), list operators (`HAS ALL`, `HAS ANY`, `HAS NONE`), paired field filters (`WITH`), color similarity and `NEAR`/`INSIDE` geographic queries.
- **Filter bar**: Narrow results by color, tags, folders, shape, dimensions, rating, favorite/explicit flags, file types, extensions, dates, duration, custom fields and plugin filters, with live result counts and saved filter presets.
- **Smart Folders**: Build rule-based saved queries with nesting, inline query expressions and **Automatic subfolders** grouped by year, month, rating, type, extension, tag or custom field.

### Organize & Automate
- **Folders, Tags and Inspector**: Organize with nested folders (icons, colors and auto-tagging), tags and color-inheriting tag groups, star ratings, Favorites, Explicit thumbnail blur and single or bulk Inspector editing.
- **Custom fields and metadata readers**: Define typed fields (text, whole and decimal numbers, yes/no, dates, single and multi-select, URLs, JSON and file references) alongside built-in EXIF/GPS, audio/video and font readers. Toggle indexing per field; manual edits survive rescans.
- **Grouped files**: Keep related files together as one asset, including Apple Live Photos, RAW + JPEG pairs, XMP sidecars, 3D materials and buffers, AI model previews or manual multi-file groups.
- **Auto-Import and Actions**: Watch folders for new files with subfolder policies and ordered condition/action rules. Build reusable multi-step **Actions** with keyboard shortcuts, and capture media, pages and screenshots from the browser with the [**Send to Curio**](https://github.com/Erehr/curio-extension) extension, also into libraries of other computers.

### Built-in Viewers & Tools
- **Images**: Logarithmic 10%–1000% zoom, smooth or pixelated scaling, transparency checkerboard, mirror and rotate (view only or write to file), animated image playback, Live Photo motion and RAW + JPEG switching.
- **Video and audio**: Direct playback of H.264, H.265, VP9, AV1 and MKV where the device supports it, and of other videos while FFmpeg converts them. Hover preview, speed and resume controls, subtitle tracks, waveforms and embedded covers.
- **Text, code, links and fonts**: Line numbers, line wrap, formatted JSON, Markdown source/rendered/side-by-side views, live web link previews and font specimens with glyph and script coverage.
- **Books, PDFs and comics**: EPUB, FB2, MOBI/AZW3, PDF and CBZ/CB7 reader with RTL manga spreads, typography controls, search, progress and bookmarks.
- **3D models**: glTF/GLB, OBJ, STL, 3MF and PLY orbit viewer with shading modes, rendered thumbnails and mesh stats.
- **Optional official plugins**: Available in [**curio-plugins**](https://github.com/Erehr/curio-plugins) as ZIP files that Curio adds directly: **AI search** (by what pictures show, with a local model), **Map** (photos on an offline world map), **Editor** (light, color, crop, masks and presets), **Converter** (JPG, PNG, WebP and AVIF), **Upscaler** (local models), **AI generation** (prompts, LoRAs and model files of ComfyUI, A1111 and others), **Book Metadata** (details and covers for EPUB files) and **Downloader** (`yt-dlp` and `gallery-dl`).
- **Built-in tools**: **Batch rename** (ordered operations, metadata tokens, counters, presets and undo), **Find duplicates** (exact BLAKE3 hash, perceptual image/video/audio similarity and archive contents) and **Compare** (side-by-side, slider, overlay and difference).

### Customizable Workspace
- **Arrangeable layouts**: Dock, collapse, edge-hover and rearrange zones and widgets per screen (main, folder, tags, viewers) and optionally per library.
- **Themes and styling**: Seven built-in dark and light theme families (Default, Nord, Catppuccin, Tokyo Night, Gruvbox, Everforest, Solarized), live theme editor, Custom CSS, typography and density controls, Windows 11 Mica/Acrylic materials, shortcut rebinding and notification sounds.
- **Languages**: Available in **English** (`en`) and **Simplified Chinese** (`zh-CN`, 简体中文), matching the system display language by default or selectable in **Settings › General › Language**.

---

## Screenshots

| | |
|---|---|
| ![Curio Spectrum 2D color map arranging photographs by hue and lightness alongside the minimap](docs/assets/screenshots/spectrum.png)<br>**Spectrum color map**: Explore results radially by dominant hue and brightness with a live minimap. | ![Curio built-in image viewer with zoom slider, toolbar controls, filmstrip and live Inspector](docs/assets/screenshots/viewer.png)<br>**Built-in viewer**: Logarithmic zoom, transforms, thumbnail strip and live Inspector metadata. |
| ![Curio's reader open in the middle of Moby-Dick with reading progress, toolbar and a strip of book covers](docs/assets/screenshots/reader.png)<br>**Built-in reader**: Reflowable EPUB, PDF and comic reader with progress tracking, bookmarks and cover thumbnails. | ![Curio Find duplicates window comparing identical and visually similar image groups side by side](docs/assets/screenshots/duplicates.png)<br>**Find duplicates**: Exact BLAKE3 hashes and perceptual image, cover, video, audio and archive matching with side-by-side comparison and metadata merge. |
| ![Curio searchable Settings window](docs/assets/screenshots/settings.png)<br>**Searchable Settings**: Application and per-library pages covering storage, fields, plugins, API and MCP. | ![Curio Auto-Import settings with watched folders, options and ordered import rules](docs/assets/screenshots/cutout-auto-import.png)<br>**Auto-Import rules**: Watch local folders with subfolder policies, ignore patterns and ordered condition/action rules. |
| ![The Android app with a folder's grid, and with a photo open above the strip](docs/assets/screenshots/android-photos.png)<br>**Android app**: Libraries on the phone and on other computers, with photos kept in their folders. | ![Network libraries in Settings: one with a copy of everything, one with the catalog only and one without a copy](docs/assets/screenshots/network-libraries.png)<br>**Network libraries**: Open libraries of another computer or a server, and keep a copy for use offline. |

![Curio seven built-in color themes: Default, Nord, Catppuccin, Tokyo Night, Gruvbox, Everforest and Solarized](docs/assets/screenshots/cutout-themes.png)

**Built-in themes**: Seven dark and light theme families with a live 15-token editor, Windows 11 Mica/Acrylic materials and CSS import/export.

---

## API, MCP and Plugins

- **Local HTTP API**: 196 operations and 24 Server-Sent Events on a single loopback port (`127.0.0.1:41733`), protected by scoped bearer tokens with permission presets, library allowlists and origin pinning, plus a zero-dependency JavaScript/TypeScript client served by the app (`curio.js` / `curio.d.ts`).
- **Built-in MCP server**: Connect AI assistants over Streamable HTTP (`POST /mcp`) with per-tool allowlists and token scoping.
- **Sandboxed plugin system**: Extend Curio with `plugin.json` manifests, sandboxed HTML/JS pages (widgets, views, windows, custom viewers, settings pages, thumbnailers and extractors) and native CLI programs for actions, URL handlers and background jobs.

---

## Installation

Download builds from [GitHub Releases](https://github.com/Erehr/curio/releases) or see the [Install guide](https://erehr.github.io/curio/start/install/) for full details:

- **Windows**: Run `Curio_<version>_x64-setup.exe` (no administrator rights required), or extract the portable ZIP and run `Curio.exe`. Both bundle FFmpeg.
- **Linux (`.deb`)**: `sudo apt install ./Curio_<version>_amd64.deb` (FFmpeg and GStreamer plugins come from the distribution).
- **Linux (`.rpm`)**: `sudo dnf install ./Curio-<version>-1.x86_64.rpm` (uses system FFmpeg and GStreamer).
- **Linux (AppImage)**: Make executable (`chmod +x Curio_<version>_amd64.AppImage`) and run. Carries GStreamer plugins and uses system `ffmpeg`.
- **macOS**: A `.dmg` for Apple Silicon or Intel, macOS 12 Monterey or later with Safari 16.4 or later. Bundles FFmpeg. The app is ad-hoc signed and not notarized: after dragging **Curio.app** into `/Applications`, run `xattr -cr /Applications/Curio.app` once or choose **Open Anyway** in **System Settings › Privacy & Security**.

- **Android**: Open `Curio-<version>-android-arm64.apk` on the phone. Android 10 or later on arm64. See [Android app](https://erehr.github.io/curio/features/libraries/android/).
- **Server (Linux)**: Run the container `ghcr.io/erehr/curio-server` (x64 and arm64) with [`compose.yaml`](server/compose.yaml), or install `curio-server-<version>-linux-x64.tar.gz` as a systemd service. See [Server](https://erehr.github.io/curio/features/libraries/server/).

### Settings & Portable Mode

By default, Curio stores application settings and default libraries in the OS user directories:

- **Windows**: `%APPDATA%\Curio` (settings, default libraries and app-level plugins)
- **Linux**: `~/.config/Curio` (settings) and `~/.local/share/Curio` (default libraries and app-level plugins)
- **macOS**: `~/Library/Application Support/Curio` (settings, default libraries and app-level plugins)

For a self-contained portable setup (such as a USB drive), launch once with `--portable` or create a `Curio data` folder next to `Curio.exe` (Windows) or the `.AppImage` / binary (Linux). Libraries on the same drive are stored with relative paths so they stay reachable across drive-letter changes. See [Storage](docs/features/libraries/storage.md).

On Android, libraries are in `Documents/Curio` and stay when the app is uninstalled. The server keeps settings and libraries in the folders it is given.

---

## Documentation

Browse the full documentation site at **[erehr.github.io/curio](https://erehr.github.io/curio/)** (built with [Zensical](https://zensical.org) from [`docs/`](docs/)):

| Section | Start here | Covers |
|---|---|---|
| **Start** | [Install](https://erehr.github.io/curio/start/install/) · [First library](https://erehr.github.io/curio/start/first-library/) · [Window](https://erehr.github.io/curio/start/window/) | Setup, first library walkthrough, workspace overview and terminology. |
| **Features** | [Features guide](https://erehr.github.io/curio/features/) | Libraries, storage, other devices, Android app, server, import/export, organization, views, Spectrum, search, smart folders, viewers, tools, customization and recovery. |
| **API & MCP** | [API overview](https://erehr.github.io/curio/api/) · [Query syntax](https://erehr.github.io/curio/api/query/syntax/) · [MCP](https://erehr.github.io/curio/api/connect/mcp/) | HTTP endpoints, tokens, JS/TS client, SSE events, MCP setup, types and all 196 operations. |
| **Plugins** | [Plugins overview](https://erehr.github.io/curio/plugins/) · [First plugin](https://erehr.github.io/curio/plugins/start/first-plugin/) · [Manifest](https://erehr.github.io/curio/plugins/manifest/) | Extension points, page runtime, UI kit, native programs, page hooks and `plugin.json` reference. |

To preview the documentation locally, install Zensical (`pip install zensical`) and run `zensical serve` in this folder.

## Companion Repositories

| Repository | Description |
|---|---|
| [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins) | Eight optional official plugins: **AI search**, **Map**, **Editor**, **Converter**, **Upscaler**, **AI generation**, **Book Metadata** and **Downloader**. |
| [**Erehr/curio-extension**](https://github.com/Erehr/curio-extension) | **Send to Curio** browser extension for Chrome, Edge, Chromium and Firefox (drag card, Alt+Click, side panel/sidebar, screenshots, site rules and offline queue). |

---

## Credits and License

Curio is free software under the **GNU General Public License v3.0** ([LICENSE](LICENSE)). See [LICENSING.md](LICENSING.md) for bundled third-party components and licenses. Each release also includes `Curio-<version>-ffmpeg-source.tar` with the source of the bundled FFmpeg and the script that builds it.
