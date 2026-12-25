---
title: Curio
description: Local-first digital asset manager for Windows, Linux, macOS and Android.
---

<div class="curio-hero" markdown>

# Curio

<p class="curio-hero-lead">A local-first digital asset manager for Windows, Linux, macOS and Android. Organize images, video, audio, documents, books, fonts, 3D models, archives, code and web links while your files stay where you expect them.</p>

<div class="curio-hero-actions">
  <a class="md-button md-button--primary" href="start/install/">Install Curio</a>
  <a class="md-button" href="features/">Explore features</a>
  <a class="md-button" href="api/">API & MCP</a>
  <a class="md-button" href="plugins/">Build plugins</a>
</div>

</div>

!!! warning "Early development"
    Curio is made mainly for its author's own use. Plugins, the API, settings and layouts can change or reset in any release, noted in the release notes. Library data is kept: newer versions open older libraries and back them up before upgrading them.

<figure class="curio-shot" markdown>
![Curio main window showing the Library sidebar, Filter bar, Masonry grid and Inspector](assets/screenshots/main-window.png)
<figcaption>Curio's main window: Library sidebar with Smart Folders and nested folders, Filter bar, Masonry grid with subfolder cards and photography, and the Inspector with color palette, notes, source link, ratings, tags, folders and properties.</figcaption>
</figure>

## Why Curio

Curio is an open-source (GNU GPL v3) alternative to proprietary asset managers such as Eagle, built on a Rust and SQLite engine with a Tauri 2 desktop window. Your files stay accessible from any file manager.

<div class="grid cards" markdown>

-   :lucide-hard-drive: **Filesystem-first storage**

    ---

    Index existing folders where they live with **Read**, **Edit** or **Full** access, or copy files into managed storage whose `files/` tree mirrors library folders with real filenames and hard links.

    [Storage & locations](features/libraries/storage.md)

-   :lucide-monitor-smartphone: **Your libraries on every device**

    ---

    Open the libraries of your computer or home server in a browser, in Curio on another computer or in the Android app. Keep a copy to use offline, and transfer new photos from the phone automatically.

    [Other devices](features/libraries/sharing.md) · [Android app](features/libraries/android.md) · [Server](features/libraries/server.md)

-   :lucide-palette: **Visual browsing & Spectrum**

    ---

    Switch between Grid, Masonry, Justified, List and the interactive **Spectrum** color map. Group assets by type, date, rating, extension, size, location or custom fields, and pin favorite folders and locations.

    [Views & Spectrum](features/browse/views.md)

-   :lucide-search: **Query language & Smart Folders**

    ---

    Combine prefix text search, filter chips, palette color matching, geographic `NEAR`/`INSIDE` queries, paired field filters (`WITH`) and nested Smart Folders with live **Automatic subfolders**.

    [Query language](api/query/syntax.md) · [Smart folders](features/search/smart-folders.md)

-   :lucide-eye: **Built-in viewers**

    ---

    View images, RAW photos, Live Photos, video with subtitles, audio waveforms, books, PDFs, comics, 3D models, Markdown, code, web links and variable fonts. An optional plugin adds AI generation metadata.

    [Supported formats](features/viewer/formats.md)

-   :lucide-plug: **Local API & built-in MCP server**

    ---

    One loopback server (`127.0.0.1:41733`) serves HTTP JSON and binary endpoints, a zero-dependency JavaScript/TypeScript client (`curio.js`), Server-Sent Events, browser capture pairing and a Streamable HTTP MCP server for AI assistants.

    [API overview](api/index.md) · [MCP setup](api/connect/mcp.md)

-   :lucide-puzzle: **Sandboxed plugin platform**

    ---

    Extend Curio with `plugin.json` manifests, sandboxed HTML/JS pages (widgets, views, windows, viewers, thumbnailers and extractors) and external programs with scoped run tokens and per-library permissions.

    [Plugin guide](plugins/index.md) · [Manifest reference](plugins/manifest/index.md)

</div>

## Get started

Curio has no account, cloud service or telemetry:

| Platform | Packages | Runtime notes |
|---|---|---|
| **Windows** | NSIS per-user installer (`Curio_<version>_x64-setup.exe`) and portable ZIP (`Curio-<version>-windows-x64-portable.zip`) | Bundles FFmpeg. The installer downloads WebView2 if it is missing. No admin rights needed. |
| **Linux** | Debian/Ubuntu (`.deb`), Fedora/openSUSE (`.rpm`) and AppImage (`.AppImage`) | Uses system WebKitGTK 4.1, GStreamer (`gst-libav`) and FFmpeg. AppImage bundles GStreamer plugins. |
| **Linux server** | Container built from the source, or `curio-server-<version>-linux-x64.tar.gz` for a systemd service | For a home server or NAS without a desktop. See [Server](features/libraries/server.md). |
| **Android** | `Curio-<version>-android-arm64.apk` | Android 10 or later on an arm64 phone or tablet. See [Android app](features/libraries/android.md). |
| **macOS** | `.dmg` builds for Apple Silicon and Intel (ad-hoc signed, not notarized) | Needs macOS 12 Monterey or later with Safari 16.4 or later; bundles FFmpeg. Run `xattr -cr /Applications/Curio.app` once after copying to `/Applications`. |

Start with [Install](start/install.md) to set up an installed or portable copy, then follow [First library](start/first-library.md) to import your first folder, tag assets and run a search.

## Features

The **Features** guide covers every workflow:

<div class="grid cards" markdown>

-   **Libraries, storage & backups**

    ---

    Manage multiple libraries in separate windows, configure in-place locations, move assets across libraries and run scheduled SQLite backups with integrity checks.

    [Libraries & files](features/libraries/manage.md)

-   **Phones, other computers & servers**

    ---

    Share chosen libraries with your devices, keep copies for offline use, copy and move assets between devices and run Curio on a computer without a desktop.

    [Other devices](features/libraries/sharing.md) · [Auto-Transfer](features/libraries/auto-transfer.md)

-   **Import, capture & export**

    ---

    Drag and drop files, capture images and pages with the **Send to Curio** browser extension, watch folders with Auto-Import rules, migrate Eagle `.library` folders and export sidecars.

    [Import & export](features/import/files.md)

-   **Organize & inspect**

    ---

    Use nested folders, tags and tag groups, favorites and explicit flags, custom typed fields, file metadata readers, grouped files and reusable multi-step actions.

    [Organize](features/organize/folders.md)

-   **Tools & customization**

    ---

    Run Batch rename with token rules, find exact and perceptual duplicates across five methods, compare two pictures side by side, dock zones and customize themes and shortcuts.

    [Tools](features/tools/rename.md) · [Customize](features/customize/layout.md)

</div>

## API & MCP

Scripts, browser extensions, plugins and AI assistants all call the same operations, with the same names, parameters and permission checks:

- **HTTP API (`POST /api/v1/<namespace>/<method>`)**: Call more than 170 operations on `http://127.0.0.1:41733`, upload binaries and stream live updates over Server-Sent Events (`POST /api/v1/events`). See [Web API and service discovery](api/connect/http.md).
- **JavaScript & TypeScript client (`curio.js`)**: Served by the running app at `/api/v1/curio.js` with TypeScript definitions at `/api/v1/curio.d.ts`. Works in browsers, Node.js, browser extensions and plugin pages. See [JavaScript and TypeScript client](api/connect/client.md).
- **Model Context Protocol (`POST /mcp`)**: Turn on the built-in Streamable HTTP MCP server in **Settings › MCP** and choose which tools and token permissions an AI assistant may use. See [Connect an MCP client](api/connect/mcp.md).
- **Browser capture markup**: Add `data-curio-*` attributes or listen for `curio:collect` on web pages to pass high-resolution files and metadata to Send to Curio. See [Browser markup](api/connect/browser-markup.md).

## Plugins

A plugin is a folder containing `plugin.json` plus any optional HTML pages or helper programs. A single plugin can combine declarative JSON and interactive code:

- **Fields, readers, filters, sorts & columns**: Declare typed custom fields, extract metadata with PNG text chunks, regex, companion JSON pointers, hidden HTML pages or CLI commands, and use values in filters, sorts, Group by and list columns.
- **UI surfaces**: Add Inspector or sidebar widgets, main-window views, standalone windows, custom format viewers with native toolbar controls and shortcuts, and Settings pages styled with Curio's theme tokens.
- **Automation & external tools**: Register item actions, URL handlers and background jobs that run bundled programs or discovered system tools (`ffmpeg`, `ffprobe`, `yt-dlp`, `gallery-dl`, `exiftool`, `magick`, `7z`).

Start with [Choose a plugin extension point](plugins/index.md) or build a starter plugin in [Create and load a plugin](plugins/start/first-plugin.md).

## Help

- **Terminology**: See [Curio terminology](start/terms.md) for how libraries, locations, folders, grouped files and screens differ.
- **Troubleshooting**: Diagnose missing files and pending operations in [Recover files and library data](features/help/storage.md), background queues in [Indexing, previews and performance](features/help/performance.md) and API/MCP/plugin issues in [Fix connection and plugin problems](features/help/connections.md).
- **Repositories**: Source code and releases are on GitHub at [**Erehr/curio**](https://github.com/Erehr/curio) (Curio, its Android app and its server), [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins) (Book Metadata, AI Generation and Downloader) and [**Erehr/curio-extension**](https://github.com/Erehr/curio-extension) (Send to Curio browser extension).
- **License**: Curio (the application, `curio.js`, starter templates and documentation examples) is free software under the **GNU General Public License v3.0**.
