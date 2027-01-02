# Settings

Open **Settings** with ++ctrl+comma++ or from the **Main menu**. Settings opens in a searchable window with pages grouped under **Preferences**, **Files & metadata** and **Extensions & connect**.

<figure class="curio-shot" markdown>
![Curio Settings window showing the left navigation and live search](../../assets/screenshots/settings.png)
<figcaption>Curio's searchable Settings window with application-level and per-library pages.</figcaption>
</figure>

## Pages

| Page | Scope | What it configures |
|---|---|---|
| **General** | Application *(and Per library)* | Language (**English**, **Simplified Chinese**), zoom, Windows 11 window material, startup, close behavior, GPU acceleration and this library's indexing, hashing and background workers. |
| **Notifications** | Application | Sound effects toggle, per-event sound checkboxes, **Test sound** button and **Import notifications** timing (*Always*, *In background*, *Failures only* or *Off*). |
| **Appearance** | Application | Dark and Light theme slots, **Follow system**, built-in and custom themes, interface font, corners, spacing, scrollbars and **Custom CSS**. |
| **Layout** | Application *(or Per library)* | Landscape and Portrait layout presets, Library and Inspector dock positions, compact rail behavior, edge-hover reveal and **Per-library layout**. |
| **Controls** | Application | **Viewer controls** (mouse wheel, **Space** mode, double-click, right-click drag to zoom, clicks on the sides) and **Grid & mouse actions** (**Tap on an asset or folder**, double-click, middle-click, side buttons, animated images). |
| **Preview** | Application | **Image viewer** (strip, upscaling, default zoom, rotation, transparency, remember zoom), **Video & audio playback**, **Web links** (**Link previews**) and **Folders** (**Folder preview**). |
| **Shortcuts** | Application | Search, record, clear and reset app, viewer, user action and plugin keyboard shortcuts with conflict detection. |
| **Storage** | Per library | Indexed **Locations**, library paths and IDs, thumbnail cache location and limit, stray or pending **Files** and Eagle `.library` import. |
| **Backup** | Per library | Manual and scheduled **Database backups**, restore list, retention count, backup folder and **Maintenance** (**Check integrity** and **Optimize**). |
| **Auto-Import** | Per library | Watched folders, each with its own switch and options, per-computer approval and ordered import rules. |
| **Auto-Transfer** | Application | Rules that copy or move new assets [from one library to another](../libraries/auto-transfer.md) by themselves, **Run now** and assets that need a decision. |
| **Grouped files** | Per library | **RAW + JPEG** display mode, built-in and plugin companion grouping rules, **Check**, **Group existing** and **Split all**. |
| **Fields** | Per library | User-defined **Custom** fields, built-in and plugin metadata fields, indexing toggles, filter kinds, failure inspection, rescans and **Clean up**. |
| **Plugins** | Per library *(tools: App)* | Built-in and external plugins across **Formats**, **Widgets**, **Windows**, **Views** and **Downloaders**, permissions, rescans and external CLI tool paths under **Tools**. |
| **Sharing** | Application | [Which libraries other devices may open](../libraries/sharing.md) and how they reach this computer, signed-in devices, **Network libraries** of other computers and their offline copies. |
| **API** | Application | Local loopback API toggle, endpoint URL, port (default `41733`), **Open from the browser** handler and scoped API tokens. |
| **MCP** | Application | Built-in Streamable HTTP MCP server (`POST /mcp`), endpoint URL and per-family toggles for exposed MCP tools. |
| **About** | Application | Curio version, portable status, copyable settings folder path, built-with stack and credits. |

In a browser on another device, and in the Android app, Settings has only the pages that apply there. Settings of a network library are changed on its computer, or on a [server](../libraries/server.md#commands) with its commands. A phone has no **Layout** page.

## Languages

Curio ships with **English** (`en`) and **Simplified Chinese** (`zh-CN`, 简体中文). By default it matches the system display language and falls back to English; pick a language explicitly under **Settings › General › Language**.

## Search & reset

- **Full-settings search**: Type in the search box at the top of Settings to filter across every page at once. Matching sections stay visible with matched words highlighted, and the left rail shows hit counts per page.
- **Reset to default**: Click **Reset to default** at the bottom of the left rail to restore stock preferences, layouts and shortcuts. Libraries, custom themes, API settings, tokens and startup options stay untouched.

## Scopes

| Scope | Where stored | Examples |
|---|---|---|
| **Application (this computer)** | `%APPDATA%\Curio` (Windows), `~/.config/Curio` (Linux), `~/Library/Application Support/Curio` (macOS) or `Curio data/` (portable) | General (window and startup), Notifications, Appearance, Controls, Preview, Shortcuts, Auto-Transfer, Sharing, API, MCP, CLI tool paths, recent libraries and computer-level plugin settings. |
| **Library (travels with `.curio`)** | Inside `<Library>.curio/library.db` (plus optional `layout.json`) | General (indexing, hashing and background work), Storage, Backup, Auto-Import (paused until approved on another computer), Grouped files, Fields, per-library Plugins and **Per-library layout**. |
| **Window (session)** | Per open window | Current folder or scope, search text, unlocked filters, filmstrip visibility, window geometry and always-on-top state. |

**Storage**, **Backup**, **Auto-Import**, **Grouped files** and **Fields** start with **Library**, the library they are about. Choosing another there opens it in Curio's window too.
