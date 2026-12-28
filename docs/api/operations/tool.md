# tool

Inspect external CLI tools discovered by Curio for plugin automation (`ffmpeg`, `ffprobe`, `yt-dlp`, `gallery-dl`, `exiftool`, `magick`, `7z`), and manage the copies a plugin downloads for itself.

## tool.list {#tool-list}

<div class="curio-meta">
  <span class="curio-badge">POST /api/v1/tool/list</span>
  <span class="curio-badge">Permission: library.read (+ exec for path)</span>
  <span class="curio-badge curio-badge--muted">Target: App</span>
  <span class="curio-badge curio-badge--muted">Callers: Web, MCP, Plugin</span>
  <span class="curio-badge">MCP: tool_list</span>
</div>

Return the status, detected version and homepage for every external CLI program Curio discovers. `Tool.path` is included only for callers holding the `exec` permission. A plugin sees the programs as its own runs do: its downloaded copy counts, and `own`, `downloadable` and `job` tell about it.

**Parameters** None (`{}`).

**Returns** [`Tool[]`](../types/runtime.md#tool).

**Example request**

=== "HTTP"

    ```bash
    curl -s -X POST http://127.0.0.1:41733/api/v1/tool/list \
      -H "Authorization: Bearer curio_..." \
      -H "Content-Type: application/json" -d '{}'
    ```

=== "JavaScript"

    ```javascript
    const tools = await curio.tool.list()
    const hasYtDlp = tools.some((t) => t.name === 'yt-dlp' && t.found)
    ```

=== "MCP"

    ```json
    {"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"tool_list","arguments":{}}}
    ```

**Example response**

```json
[
  {
    "name": "ffmpeg",
    "title": "FFmpeg",
    "about": "Convert video, audio and animated images",
    "found": true,
    "version": "9.0.2",
    "homepage": "https://ffmpeg.org/download.html",
    "chosen": false
  },
  {
    "name": "yt-dlp",
    "title": "yt-dlp",
    "about": "Download video and audio from web pages",
    "found": false,
    "version": null,
    "homepage": "https://github.com/yt-dlp/yt-dlp",
    "chosen": false
  }
]
```

**Events and errors** Read-only. Returns `401 unauthorized` without a valid token, or `403 not_allowed` without `library.read`. See [Long-running jobs and tools](../../plugins/programs/jobs.md) to declare and run tools in plugins.

## tool.download {#tool-download}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: exec</span>
  <span class="curio-badge curio-badge--muted">Target: App</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Download the plugin's own copy of a program, or its newest version, from the address in its manifest's [`tool_downloads`](../../plugins/manifest/index.md#tool_downloads). The file goes to `tools` in the plugin's [data folder](../../plugins/pages/state.md#plugin-data), and the plugin's [`process.run`](process.md#process-run) uses it before the computer's own. A path chosen in **Settings › Plugins › Tools** still comes first. Curio never downloads or updates a program by itself, so call this only when the user asks for it.

A copy that already has the listed checksum isn't downloaded again. A new one replaces it once its checksum matches and a tool Curio knows has started.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` | `string` | *Required.* A name in the manifest's `tool_downloads`. |

**Returns** `{ job: string }`. The [job](job.md) counts megabytes, and its result is `{ changed: boolean }`, `false` when the copy was the newest already. While one is under way, the same job is answered.

**Example request**

=== "Plugin page"

    ```javascript
    const { job } = await curio.tool.download({ name: 'yt-dlp' })
    curio.on('job.finished', ({ data }) => {
      if (data.id === job && data.state === 'done') console.log(data.result.changed)
    })
    ```

**Example response**

```json
{ "job": "job-5c1f0e9a4b7d4f0c8a52d3a6b1e7f890" }
```

**Events and errors** Emits [`job.started`](../events/jobs.md#job-started), [`job.progress`](../events/jobs.md#job-progress) and [`job.finished`](../events/jobs.md#job-finished), whose `error` says what went wrong. The window shows that error too. Returns `403 not_allowed` outside plugin callers, without `exec` or on [another device](../../plugins/pages/runtime.md#other-devices), or `422 failed` if the manifest doesn't list `name`.

## tool.remove {#tool-remove}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: exec</span>
  <span class="curio-badge curio-badge--muted">Target: App</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Delete the plugin's own copy of a program and of those that come with it. Its runs then use the computer's again.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `name` | `string` | *Required.* A name in the manifest's `tool_downloads`. |

**Returns** [`Done`](../types/runtime.md#done).

**Example request**

=== "Plugin page"

    ```javascript
    await curio.tool.remove({ name: 'yt-dlp' })
    ```

**Example response**

```json
{ "success": true }
```

**Events and errors** Returns `403 not_allowed` as above, or `422 failed` if the manifest doesn't list `name` or the program is in use.
