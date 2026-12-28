# Curio plugins

The companion [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins) repository provides three optional plugins built exclusively on the public plugin API. Their manifests and pages serve as reference implementations for plugin windows, network access, downloaders and companion grouping.

## Book Metadata (`curio.book-metadata`)

Book Metadata finds details and large covers for EPUB files in online sources, shows them beside the current values and writes the chosen ones.

- **Window & action**: Declares one `windows[]` entry and a `Fetch book metadata` action (`"where": ["item-menu", "toolbar"]`, `"exts": ["epub"]`) that opens it for the selected books.
- **Network access**: Lists every host in `network[]` and reaches them with `net.request`.
- **Built-in fields**: Declares no fields of its own. `write_fields` lists the built-in book fields it may change with `item.update`.
- **File changes**: Writes the rewritten EPUB through `item.writeUrl`, then updates the cover with `item.setThumbnail` and the name with `item.rename`.

## AI generation (`curio.ai-generated`)

AI generation extracts prompt and model metadata from generated images and model weight bundles without custom UI pages. It pairs multi-value LoRA tags with numeric strengths and turns double-clicking a model file into a filtered search.

- **Minimal permissions**: Requires only `["files.read"]`.
- **Paired fields**: Declares `lora` (`multi_select`) paired with `lora_strength` (`float`, `"pair": "lora"`), enabling per-LoRA strength filters in the Filter bar and `lora = X WITH lora_strength >= 0.7` queries.
- **Model bundles**: Registers `.safetensors`, `.sft`, `.ckpt` and `.gguf` under custom `"type": "Models"` with two companion rules (`preview` with `"cover": true` and `metadata` for `.metadata.json`, `.civitai.info`, `.json` and `.txt`).
- **Open-as-filter**: Declares `"open": { "show_with": ["lora", "model"] }` so double-clicking a model item switches Curio to **All** filtered to every picture generated with that checkpoint or LoRA.
- **Named filters & sorts**: Contributes `AI-generated`, `AI models` and `≤ 12 steps` filters plus `Steps` and `CFG` sorts.

## Downloader (`curio.downloader`)

Downloader runs `yt-dlp` and `gallery-dl` for addresses added to Curio's **Downloads** window.

- **Downloaders**: Declares two `downloaders[]` with their `domains`, `tools`, `concurrency`, `priority` and `options`, which Curio draws in the **Downloads** window.
- **Programs**: Starts the tools as jobs (`exec`) and reads their output from `job.output` and `job.finished`. Its settings page downloads copies of its own from the addresses in `tool_downloads`.
- **Progress & results**: Reports through `download.progress`, adds each file with `download.file`, turns a playlist into separate entries with `download.expand` and ends with `download.finish`.
