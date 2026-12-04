# Formats

Curio indexes every file in a library, assigns a format family and selects a decoder or viewer for its extension. You can turn off individual built-in format families in **Settings › Plugins**. Optional plugins add dedicated viewers, thumbnails and metadata extractors for books, comics, PDFs, 3D models and AI generation metadata.

## By family

Each built-in format family appears as a toggle in **Settings › Plugins**. Turning a family off stops Curio from generating thumbnails, extracting metadata or opening those extensions in built-in viewers while keeping the files indexed as plain files.

| Family | Extensions | Built-in viewer |
|---|---|---|
| **Images** (web-native) | `jpg`, `jpeg`, `jfif`, `jpe`, `png`, `apng`, `gif`, `webp`, `avif`, `svg`, `bmp`, `ico` | Image viewer; animated GIF, WebP and APNG play directly |
| **Images** (other raster) | `tif`, `tiff`, `tga`, `qoi`, `dds`, `hdr`, `pnm`, `ppm`, `pgm`, `icns`, `insp` | Decoded PNG preview at stage resolution |
| **Images** (modern & layered) | `heic`, `heif`, `hif`, `jxl`, `psd`, `psdt`, `psb`, `exr`, `kra`, `ora`, `pcraft`, `pdn`, `procreate`, `xcf` | Decoded or embedded preview; sharpens when zooming |
| **Images** (camera RAW) | `arw`, `cr2`, `cr3`, `crw`, `dng`, `nef`, `nrw`, `orf`, `raf`, `rw2`, `pef`, `srw`, `sr2`, `raw`, `3fr`, `erf`, `x3f`, `mrw` | Embedded preview up to full embedded size |
| **Images** (vector / PostScript) | `ai`, `ait`, `eps` | Decoded preview |
| **Video** (native playback) | `mp4`, `mov`, `m4v`, `webm` | Native WebView video player |
| **Video** (transcoded) | `mkv`, `avi`, `wmv`, `mpg`, `mpeg`, `mts`, `m2ts`, `ts`, `flv`, `f4v`, `3gp`, `ogv`, `ogm` | Converted once to a cached MP4 (remuxed if H.264, else H.264/AAC) |
| **Audio** | `mp3`, `wav`, `flac`, `ogg`, `oga`, `opus`, `aac`, `m4a`, `aiff`, `aif`, `wma` | Audio player with cover art and cached waveform |
| **Documents** | `pdf`, `txt`, `md`, `markdown`, `csv`, `tsv`, `log`, `srt`, `vtt`, `doc`, `docx`, `xls`, `xlsx`, `ppt`, `pptx`, `potx`, `odt`, `ods`, `odp`, `odg`, `rtf`, `key`, `pages`, `number`, `numbers`, `rst`, `adoc`, `tex`, `nfo`, `org` | Text files open in the text viewer; `pdf` opens in Reader or the WebView PDF viewer; Office files open in the default app |
| **Code** | `html`, `htm`, `mhtml`, `mht`, `xhtml`, `json`, `jsonc`, `json5`, `jsonl`, `ndjson`, `geojson`, `webmanifest`, `ipynb`, `xml`, `xsl`, `xslt`, `xaml`, `csproj`, `sln`, `js`, `mjs`, `cjs`, `jsx`, `ts`, `mts`, `cts`, `tsx`, `css`, `scss`, `sass`, `less`, `yaml`, `yml`, `toml`, `ini`, `cfg`, `conf`, `env`, `properties`, `diff`, `patch`, `bib`, `sh`, `bash`, `zsh`, `fish`, `bat`, `cmd`, `ps1`, `psm1`, `py`, `pyw`, `rs`, `c`, `h`, `cpp`, `cc`, `cxx`, `hpp`, `hh`, `cs`, `java`, `kt`, `kts`, `go`, `rb`, `php`, `lua`, `sql`, `r`, `swift`, `dart`, `scala`, `ex`, `exs`, `erl`, `hs`, `ml`, `zig`, `nim`, `vue`, `svelte`, `astro`, `glsl`, `wgsl`, `hlsl`, `dockerfile`, `makefile`, `cmake`, `gradle`, `proto`, `graphql`, `gql`, `m`, `mm`, `pl`, `pm`, `fs`, `fsx`, `vb`, `pas`, `asm`, `jl`, `clj`, `cljs`, `elm`, `groovy`, `tcl`, `coffee`, `tf`, `hcl`, `nix`, `v`, `sv`, `vhd`, `vhdl` | Text viewer with syntax colors; JSON opens as a tree, HTML and saved pages (`mhtml`, `mht`) render inert |
| **Links** | `url`, `webloc` | Live web page in an isolated WebView, or embedded YouTube player |
| **Design projects** | `xd`, `cdr`, `skp`, `dwg`, `clip`, `af`, `afpub`, `afdesign`, `afphoto`, `indd`, `indt`, `idml`, `prd`, `fig`, `sketch`, `pxd`, `skt`, `graffle`, `mindnode`, `xmind`, `eddx`, `emmx`, `ps`, `vectorcraft` | Default system app (thumbnail shown in viewer) |
| **Archives** | `zip`, `rar`, `7z`, `tar`, `gz`, `tgz`, `xz` | Default system app (or Reader plugin for comic archives) |
| **Fonts** | `ttf`, `otf`, `ttc`, `otc`, `woff`, `woff2`, `dfont` | Built-in Font viewer (Sample text, Waterfall, Glyphs and Details) |
| **3D models** | `glb`, `gltf`, `obj`, `stl`, `3mf`, `ply`, `fbx`, `3ds`, `dae`, `ifc` | **3D models** plugin viewer for `stl`, `3mf`, `obj`, `glb`, `gltf` and `ply`; default app for others |
| **3D scenes** | `blend`, `c4d` | Default system app |

!!! note "Platform differences"
    - **Windows**: Curio bundles `ffmpeg.exe` and `ffprobe.exe` in `resources/ffmpeg/` and queries the Windows shell thumbnail cache for formats with registered desktop thumbnail providers.
    - **macOS**: Ad-hoc signed, non-notarized macOS builds (macOS 12 Monterey or later, Apple Silicon and Intel) bundle `ffmpeg` and `ffprobe`. macOS Quick Look supplies OS thumbnails for PDFs, Office, Pages, Keynote and installed Quick Look extensions.
    - **Linux**: Curio uses the system `ffmpeg` package and GStreamer codecs for playback. Linux has no OS thumbnailer fallback.

## Capabilities

Every indexed file is searchable by name and path, taggable and assignable to folders. Beyond indexing, each asset can use up to four pipelines:

1. **Thumbnails**: Background workers generate thumbnails, prioritizing assets visible on screen. Thumbnail resolution matches your cache setting (320 px, 480 px or 960 px).
2. **Viewer previews**: Opening a picture shows its cached thumbnail at fitted dimensions first, then swaps in a preview sized in 256 px steps (up to 8192 px). Zooming requests sharper pixels on demand; JPEGs use scaled DCT decoding for speed.
3. **Playback**: Video and audio play through the WebView's hardware-accelerated media engine. FFmpeg converts unsupported containers or codecs once into a cached playable MP4.
4. **Metadata extraction**: Built-in extractors read image EXIF and dimensions, video and audio encoding, audio tags (artist, album, title, track, disc, year, genre and composer) and font tables. Optional plugins supply additional fields.

## Images & RAW

Web-native images (`jpg`, `png`, `gif`, `webp`, `avif`, `bmp`, `ico`, `svg`) render directly in the viewer without transcoding. Curio detects animated `gif`, `webp` and `apng` files from their headers during import. Their thumbnails stay on the first frame while playback runs on hover or continuously according to **Settings › Controls › Animated images**.

SVG files render safely offline: inline `data:` images work, while external URLs and local file references are blocked. Untrusted SVGs cannot read local files or make network requests.

Camera RAW files (`cr2`, `cr3`, `nef`, `arw`, `dng`, `raf`, `orf`, `rw2` and related formats) extract the largest embedded preview stored by the camera and rotate it upright. Layered and design files (`psd`, `psb`, `xcf`, `kra`, `ora`, `procreate`, `pdn`, `pcraft`, `af`, `afphoto`, `afdesign`, `afpub`, `vectorcraft`, `clip`, `cdr`, `indd`, `sketch`, `fig`, `xd`, `blend`) use the preview the file carries, FFmpeg or OS thumbnailers. Photoshop files (`psd`, `psb`) show their merged picture, read directly at the size needed (RGB, CMYK, grayscale, indexed and bitmap, 8 or 16 bits), or their small thumbnail when saved without one. GIMP files (`xcf`) carry no preview, so Curio draws their visible layers together with opacity, offsets and masks, treating every blend mode as normal.

Curio automatically groups Live Photo `.mov` clips, `.aae` edit files and `.xmp` sidecars into their primary photo or video. Turn on **RAW + JPEG** grouping in **Settings › Grouped files** to pair RAW files with matching JPEG or HEIC files. See [Keep related files in one asset](../organize/grouped-files.md) and [Inspect pictures](images.md).

## Media & fonts

Video files in `mp4`, `mov`, `m4v` and `webm` play directly when the platform WebView supports their codecs. Other containers (`mkv`, `avi`, `wmv`, `flv`, `ts`, `mpg`, `3gp`, `ogv`) are remuxed or transcoded once by FFmpeg into a cached MP4. Audio files open in the built-in player with cover art, a cached waveform timeline and searchable audio tags. See [Play video and audio](media.md).

Font files (`ttf`, `otf`, `ttc`, `otc`, `woff`, `woff2`, `dfont`) read their OpenType tables directly without loading the full file into memory. Curio draws three-line script-aware thumbnails and opens fonts in the built-in Font viewer with sample text, waterfall, glyphs and variable axis sliders. Legacy Type 1 (`pfb`, `pfa`), bitmap (`fon`, `fnt`), `eot` and SVG fonts are not rendered because the WebView cannot load them. See [Preview fonts](fonts.md).

## Docs & archives

Without optional plugins, PDF files render their first-page thumbnail with `pdftoppm` (if installed) or the OS thumbnailer, and open in the WebView's built-in PDF viewer.

With the optional **Reader** plugin (`curio.reader`) enabled, Curio adds:

- **PDF** (`pdf`): Rendered cover thumbnails and an interactive reader with outline, search, bookmarks and reading progress.
- **Ebooks** (`epub`, `fb2`, `fbz`, `mobi`, `azw3`, `azw`, `prc`): Cover extraction, bibliographic metadata and paginated or scrolled reading.
- **Comics** (`cbz`, `cb7`): First-image covers in reading order, two-page spreads, continuous strip and page grids.

`zip`, `7z`, `cbz` and `cb7` archives use their first image in reading order as their thumbnail, with or without the Reader. Other archives (`rar`, `tar`, `gz`, `tgz`, `xz`) stay indexed and open in your system's default archive app. See [Read books, PDFs and comics](reader.md).

## Text, code & 3D

Curio separates prose documents (`.txt`, `.md`, `.markdown`, `.csv`, `.log`, `.srt`, `.vtt` under **Documents**) from source code and structured data (`.html`, `.json`, `.xml`, `.js`, `.ts`, `.css`, `.py`, `.rs` and similar formats under **Code**). Text and code files open in the built-in text viewer with line wrapping, line numbers, syntax colors, a JSON tree, rendered Markdown and inert web pages. See [Read text, code and web links](text-links.md).

Saved web links (`.url` and `.webloc`) belong to the **Links** asset type. Link previews are off by default so scanning links does not contact external sites; turn on **Settings › Preview › Web links › Link previews** to capture page screenshots and YouTube thumbnails.

3D models (`glb`, `gltf`, `obj`, `stl`, `3mf`, `ply`, `fbx`, `3ds`, `dae`, `ifc`) and 3D scenes (`blend`, `c4d`) are separate format families so turning off 3D models keeps Blender and Cinema 4D thumbnails active. Files whose extension matches no built-in family or active plugin stay indexed under **Other** and open in their default app.

## Fallbacks

When generating thumbnails, Curio checks enabled plugin thumbnailers first, then embedded previews and OS thumbnails (Windows shell cache or macOS Quick Look). It then falls back to built-in decoders, FFmpeg, `pdftoppm` and finally a file-type icon.

Assets without a built-in or plugin viewer show their thumbnail or file-type icon in the viewer stage. Launch them in your system's default app with **Open with default app** (++shift+alt+o++) or by middle-clicking the viewer stage.

## Plugins

Optional plugins (installed via **Settings › Plugins**) add viewers, thumbnailers, custom fields and custom display types that appear in **Group by › Type**, the **Types** filter and the List **Type** column:

| Plugin | Adds support for | Custom type & features |
|---|---|---|
| [**Reader**](reader.md) (`curio.reader`) | `pdf`, `epub`, `fb2`, `fbz`, `mobi`, `azw3`, `azw`, `prc`, `cbz`, `cb7` | Registers **Books** type, covers, bibliographic metadata, reading progress and interactive reader |
| [**3D models**](models.md) (`curio.models`) | `stl`, `3mf`, `obj`, `glb`, `gltf`, `ply` | Interactive 3D orbit viewer, rendered thumbnails, geometry metadata and companion grouping |
| [**AI generation**](ai.md) (`curio.ai-generated`) | Images with generation metadata plus `.safetensors`, `.sft`, `.ckpt`, `.gguf` weights | Registers **Models** type, extracts prompts and paired LoRA strengths, groups previews/sidecars and opens matching images |
