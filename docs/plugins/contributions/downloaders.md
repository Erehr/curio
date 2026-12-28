# Downloaders

Downloader contributions (`downloaders[]`) integrate directly with Curio's **Downloads** window and persistent download queue. When a URL matches an enabled downloader, Curio tracks it alongside direct downloads with live progress, concurrency limits, cancellation, retries, error logs and automatic import into the user's chosen folder and tags.

Use `downloaders[]` when a plugin downloads files from supported sites (such as `yt-dlp` or `gallery-dl`). Use [`urls[]`](urls.md) only to open a custom interactive window or view before importing.

## Manifest declaration

Declare one or more downloaders in `plugin.json`:

```json
{
  "permissions": ["library.read", "files.write", "metadata.write", "exec"],
  "tools": ["yt-dlp", "ffmpeg"],
  "downloaders": [
    {
      "id": "yt-dlp",
      "title": "Video & Audio",
      "icon": "video",
      "domains": ["youtube.com", "youtu.be", "vimeo.com"],
      "page": "runner.html",
      "settings_key": "ytdlp",
      "options": [
        { "key": "resolution", "label": "Quality", "kind": "select", "default": "best", "options": [{ "value": "best", "label": "Best available" }, { "value": "1080", "label": "Up to 1080p" }] },
        { "key": "extraArgs", "label": "Extra flags", "kind": "text", "default": "" }
      ],
      "concurrency": 2,
      "priority": 10
    }
  ]
}
```

See [Actions, URLs & downloaders](../manifest/actions.md#downloaders-id) for every manifest key and default.

- **Domains (`domains`)**: Case-insensitive hostnames matched against the URL host and its subdomains (`youtube.com` matches `www.youtube.com` and `music.youtube.com`, not `notyoutube.com`).
- **Whole-URL patterns (`patterns`)**: Optional `*` glob patterns matched case-insensitively against the full URL, identical to `urls[].patterns`.
- **Priority and specificity**: When multiple enabled downloaders match a URL, specific `patterns` win over `domains`, longer host suffixes win over shorter ones, and `priority` breaks ties.
- **Per-downloader toggles**: Users can switch individual downloaders on or off in the **Downloads** window without disabling the rest of the plugin.
- **Explicit selection and bypass**: Passing `"downloader": "<plugin>/<id>"` to [`item.add.fromUrls`](../../api/operations/item-add.md#item-add-fromurls) runs that downloader on any URL regardless of its `domains`/`patterns`. Choosing **Direct** or **URL** under **Download with** (or passing `"handlers": false`) skips all downloaders and URL handlers.
- **Precedence over `urls[]`**: Enabled `downloaders[]` match before `urls[]`. Curio never routes URLs added by a plugin back into that same plugin's downloaders.

## Runner modes

Each downloader declares either **`page`** or **`run`** (mutually exclusive):

### Page runner (`page`)

A page runner is a hidden HTML/JS page hosted by Curio's main window (the same mechanism as `thumbnail_page` and `extractors[].page`), or [run without one](#without-a-window). It needs no compiled binaries or scripting runtimes and works identically on Windows, macOS and Linux by invoking system tools through [`process.run`](../../api/operations/process.md#process-run).

1. Curio sends a queued `plugin.download` event to the hidden page with `{ id, handler, url, referer, name, place }`.
2. The page runs a declared tool (for example `curio.process.run({ tool: 'yt-dlp', args, wait: false })`) or fetches data, and reports live updates via `download.progress`:

```javascript
const curio = Curio.connect()
const active = new Map()

curio.on('plugin.download', async ({ data }) => {
  const { id, url } = data
  try {
    const run = await curio.process.run({
      tool: 'yt-dlp',
      args: ['--no-playlist', url],
      wait: false,
    })
    active.set(id, run.job)
    // Linking the child job lets Curio cancel the tool process if the user cancels the download.
    await curio.download.progress({ id, job: run.job, text: 'Starting' })
    // ...parse job.output events and call curio.download.progress({ id, done, total, title, text })
    // ...import each downloaded file inside run.folder:
    await curio.download.file({ id, path: `${run.folder}/video.mp4`, name: 'Clip' })
    await curio.download.finish({ id })
  } catch (err) {
    await curio.download.finish({ id, error: err.message })
  } finally {
    active.delete(id)
  }
})

curio.on('plugin.downloadCancel', ({ data }) => {
  const job = active.get(data.id)
  if (job) curio.job.cancel({ job }).catch(() => {})
})
```

- **Path sandboxing**: `download.file` accepts only files inside the plugin's own process scratch directories (or files allowed when `files.outside` is granted). Passing any other path fails with `not_allowed`. A file in the scratch directories is moved into the library; one elsewhere is copied and stays where it is. `companions: [{ path, role, suffix, cover? }]` groups further files onto the asset; a subtitle with the suffix `.vtt` or `.srt` shows in the video player.
- **Live cover thumbnails**: Passing `thumbnail: "https://..."` to `download.progress` (or on each entry in `download.expand`) asks Curio to fetch and scale the cover image in the background and show it on the queue row before the file finishes importing.
- **Playlist and multi-item expansion**: Call `download.expand({ id, entries, ready? })` to replace a running playlist, channel or multi-image post row with separate queue rows (1–5000 entries) inheriting destination metadata, handler and in-memory cookies. Expanded child records receive `expanded: true` in `plugin.download`.
- **Fetch / preview mode (`probe`)**: When the user clicks **Fetch** in the **Downloads** window, `plugin.download` receives `probe: true`. Fetch only titles, thumbnails and sizes (without downloading full media), then call `download.finish({ id, ready: true })` (or `download.expand({ id, entries, ready: true })`) to park each item paused on the list until the user starts it.
- **Direct HTTP without `exec`**: Pure-JS downloaders with `network` permission can call `download.request` (small UTF-8/JSON GET up to 2 MB, enforcing `network[]` on every hop) and `download.fetch` (streaming download to disk with live progress, cancellation, headers other than `Accept` and `Accept-Language` and cookies sent to the first host only, and optional grouped `companions[]` such as cover previews and `.metadata.json` sidecars).
- **Interruptions**: Queued items resume when the library opens again, and a download whose window was reloaded starts again. A page silent for 15 minutes, with no `process.run` job of its own running, fails its download.

#### Without a window {#without-a-window}

`curio-server` and libraries open in the background have no window. There Curio runs the scripts of `downloaders[].page` and [`extractors[].page`](../manifest/extractors.md) in a JavaScript engine of its own (QuickJS), so the same page serves both. It has:

- `/curio/ui/curio.js`, classic scripts, ES modules and `import()` of the plugin's own files.
- Timers, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, `crypto.randomUUID`, `crypto.getRandomValues`, `structuredClone`, `AbortController`, `console` and window events.
- `fetch` for the plugin's own files and for the addresses of [`item.fileUrl`](../../api/operations/item-files.md#item-fileurl), also with `Range`. One answer is at most 96 MB. Other sites answer through [`net.request`](../../api/operations/net.md#net-request), `download.request` and `download.fetch`.
- `document.documentElement.lang`. Of `Intl` only plain versions of `PluralRules`, `Collator` and `NumberFormat`, the same for most languages.

There is no DOM to build or measure, no canvas, storage or `Blob`. `ui.*`, `dialog.*` and operations that answer with a file fail with `not_available`. A page whose scripts fail while loading, or that doesn't subscribe to its event within 20 seconds, can't be used there: its downloads fail and say that they need a window, and files it reads wait for one. What it writes to `console` is in Curio's log.

### Program runner (`run`)

A program runner is an external executable or script spawned directly by Curio's download queue (requires `exec`). It works the same with and without a window.

Executable paths support `{os}` (`windows`, `linux`, `macos`), `{arch}` (`x86_64`, `aarch64`) and `{exe}` (`.exe` on Windows, empty elsewhere), resolved relative to the plugin folder.

Curio creates an empty scratch folder for each download and writes one JSON line to `stdin`:

```json
{
  "api": 1,
  "event": "download",
  "id": "019...",
  "handler": "my-dl",
  "url": "https://example.com/post/123",
  "referer": null,
  "name": null,
  "dir": "/path/to/<Library>.curio/downloading/019...",
  "cookiesFile": null,
  "place": { "folders": [3], "tags": ["saved"], "annotation": null, "sourceUrl": null, "rating": null, "fields": {} },
  "settings": {}
}
```

When the download arrived with browser cookies and the plugin has the `cookies` permission, `cookiesFile` points to a temporary Netscape `cookies.txt` file outside `dir` (deleted immediately when the program exits).

The program writes newline-delimited JSON messages to `stdout`:

| `type` | Fields | Meaning |
|---|---|---|
| `"progress"` | `done?`, `total?`, `title?`, `text?` | Updates the row's progress bar (`done / total`), title and status line. |
| `"file"` | `path`, `name?`, `url?`, `annotation?`, `tags?`, `fields?` | Imports a downloaded file into the library (relative paths resolve against `dir`). |
| `"error"` | `message` | Marks the download failed with `message`. |
| `"done"` | — | Finishes the download; exiting with status `0` after emitting at least one `file` also succeeds. |

- **Path sandboxing**: Every `file` path must resolve inside `dir` (unless the plugin holds `files.outside`). Curio deletes `dir` automatically once the run finishes.
- **Logging and cancellation**: `stderr` (and non-JSON `stdout` lines) are captured up to 8 KB and shown under **Show log** if the download fails. Cancelling a download terminates the entire process group.

## Embedded settings (`settings`)

Set `downloaders[].settings` to an HTML file inside the plugin folder to show settings directly inside the downloader's collapsible card in the **Downloads** window.

- Load `/curio/ui/curio.js` and `/curio/ui/curio.css` as in a standard [Settings page](surfaces.md#settings).
- Persist preferences with `curio.plugin.settings.get()` and `curio.plugin.settings.set(...)` (namespace keys per downloader if one plugin declares several).
- Curio automatically resizes the embedded card to match the page's content height.

## Security

- **Browser cookies (`cookies` permission)**: Browser cookies sent from **Send to Curio** are held strictly in memory and never stored in the queue file. Curio exposes them to a downloader plugin only when the plugin declares and is granted the `cookies` permission:
  - **Page runners (`page`)** receive only a boolean `hasCookies` in `plugin.download` (raw values never enter the page). Passing `download: id` and `{cookies}` in `process.run` `args` substitutes a temporary Netscape `cookies.txt` file outside `CURIO_RUN_FOLDER` that Curio deletes immediately when the process exits or is cancelled. Arguments that hold an address (`://`) are passed on unchanged.
  - **Program runners (`run`)** receive `cookiesFile` in `stdin` pointing to a temporary Netscape `cookies.txt` file outside `dir`, deleted immediately on exit.
- **Field write scoping**: Metadata fields passed to `download.file` or `{ "type": "file" }` obey the same plugin ownership and `metadata.write` rules as `item.update`.
- **Private networks**: Built-in direct downloads block loopback and private network targets; third-party tools run with the user's explicit `exec` permission.
