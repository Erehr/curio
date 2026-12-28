# Curio plugins

The companion [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins) repository provides eight optional plugins built exclusively on the public plugin API. Their manifests and pages serve as reference implementations for views, plugin windows, network access, downloaders and companion grouping.

## AI search (`curio.ai-search`)

AI search is a view that uses the toolbar's search box and lists its results in Curio's own grid.

- **View with its own search**: `views[].search` puts the toolbar's search box in its hands, `plugin.search` brings what is typed, and `view.showItems` lists assets in the order it gives, named by `views[].order`.
- **Large files**: Keeps the model in `plugin.data`, for every library, and the index in `plugin.cache`, which can be made again.
- **Changes**: Listens to `items.changed` and compares `thumbnailVersion` to index only what is new.

## Map (`curio.map`)

Map shows what the search and the Filter bar find on a map instead of in the grid.

- **View with its own display**: `views[].query` limits it to assets with a position. `item.values` reads the positions of all results at once, `view.cards` tells what cards show, and `view.setDisplay` changes their size.
- **Curio's own menu**: `selection.menu` opens it for the selected pins.
- **Parts of large files**: Reads map tiles from `plugin.data.fileUrl` with Range requests.

## Editor, Converter and Upscaler

`curio.editor`, `curio.converter` and `curio.upscaler` open a window for the selected pictures and write files.

- **Results as files**: `item.writeUrl` replaces the asset's file, also with one of another type, adds one beside it or puts it into the asset's group (`mode: 'member'`), where `item.setMain` can make it the main one.
- **Work in workers**: Encoders and models run as WebAssembly or WebGPU in the page's own workers, without a program to install.
- **Values for each asset**: Editor keeps the sliders of every version with `plugin.itemState`.
- **Files added by hand**: Upscaler opens its folder with `plugin.data.reveal` and lists the models found there.

## Book Metadata (`curio.book-metadata`)

Book Metadata finds details and large covers for EPUB files in online sources, shows them beside the current values and writes the chosen ones.

- **Window & action**: Declares one `windows[]` entry and a `Fetch book metadata` action (`"where": ["item-menu", "toolbar"]`, `"exts": ["epub"]`) that opens it for the selected books.
- **Network access**: Lists every host in `network[]` and reaches them with `net.request`.
- **Built-in fields**: Declares no fields of its own. `write_fields` lists the built-in book fields it may change with `item.update`.
- **File changes**: Writes the rewritten EPUB through `item.writeUrl`, then updates the cover with `item.setThumbnail` and the name with `item.rename`.

## AI generation (`curio.ai-generated`)

AI generation extracts prompt and model metadata from generated pictures, videos and model files. It pairs multi-value LoRA tags with numeric strengths and turns double-clicking a model file into a filtered search.

- **Readers as pages**: Three `extractors[]` share one hidden page. Pictures are read with `item.pngText` and `item.exif`, videos and models by Range requests to their `fileUrl`.
- **Paired fields**: Declares `lora` (`multi_select`) paired with `lora_strength` (`float`, `"pair": "lora"`), enabling per-LoRA strength filters in the Filter bar and `lora = X WITH lora_strength >= 0.7` queries.
- **Model bundles**: Registers `.safetensors`, `.sft`, `.ckpt` and `.gguf` under custom `"type": "Models"` with two companion rules (`preview` with `"cover": true` and `metadata` for `.metadata.json`, `.civitai.info`, `.json` and `.txt`).
- **Open-as-filter**: Declares `"open": { "show_with": ["lora", "model"] }` so double-clicking a model item switches Curio to **All** filtered to every picture generated with that checkpoint or LoRA.
- **Named filters & sorts**: Contributes `AI-generated`, `AI models` and `≤ 12 steps` filters plus `Steps` and `CFG` sorts.

## Downloader (`curio.downloader`)

Downloader runs `yt-dlp` and `gallery-dl` for addresses added to Curio's **Downloads** window.

- **Downloaders**: Declares two `downloaders[]` with their `domains`, `tools`, `concurrency`, `priority` and `options`, which Curio draws in the **Downloads** window.
- **Programs**: Starts the tools as jobs (`exec`) and reads their output from `job.output` and `job.finished`. Its settings page downloads copies of its own from the addresses in `tool_downloads`.
- **Progress & results**: Reports through `download.progress`, adds each file with `download.file`, turns a playlist into separate entries with `download.expand` and ends with `download.finish`.
