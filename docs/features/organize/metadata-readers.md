# Metadata

Curio ships with built-in metadata readers covering photos, fonts, audio, videos, books, 3D models and web shortcuts. Plugins can add more. All of them run in the background.

## Camera & EXIF

The built-in EXIF reader runs on `png`, `jpg`, `jpeg`, `jfif`, `tif`, `tiff`, `webp`, `heic`, `heif`, `avif`, `dng`, `nef`, `cr2` and `arw` files. It reads EXIF metadata from WebP files as well, including files exported by Pillow or ComfyUI. Text values that look like embedded ComfyUI JSON graphs (`prompt:{...}` or `workflow:{...}` stored inside `Make` or `Model`) are ignored so they are not mistaken for camera models.

| Field | Type | Notes |
|---|---|---|
| **Camera** (`camera`) | Text | Combines EXIF `Make` and `Model` without duplicating the manufacturer prefix |
| **Lens** (`lens`) | Text | EXIF `LensModel` |
| **ISO** (`iso`) | Whole number | EXIF `PhotographicSensitivity` |
| **Aperture** (`aperture`) | Decimal number | EXIF `FNumber`, rounded to 1 decimal place |
| **Shutter** (`shutter`) | Text | EXIF `ExposureTime` formatted display value (such as `1/250`) |
| **Focal length** (`focal_length`) | Decimal number | EXIF `FocalLength` in mm, rounded to 1 decimal place |
| **Date taken** (`taken_at`) | Date and time | EXIF `DateTimeOriginal` normalized to `YYYY-MM-DD HH:MM:SS` |

In the default Inspector layout, these fields appear inside the **Camera** widget, which starts collapsed.

## GPS

The EXIF reader extracts geographic coordinates whenever valid GPS tags are present:

| Field | Type | Notes |
|---|---|---|
| **Latitude** (`gps_lat`) | Decimal number | Signed degrees (`S` negative), rounded to 6 decimal places |
| **Longitude** (`gps_lon`) | Decimal number | Signed degrees (`W` negative), rounded to 6 decimal places |
| **Altitude** (`gps_alt`) | Decimal number | Meters above sea level (`GPSAltitudeRef = 1` negative), rounded to 1 decimal place |

Files with no GPS tags, `0, 0` placeholder coordinates or out-of-range values (`|lat| > 90` or `|lon| > 180`) leave `gps_lat`, `gps_lon` and `gps_alt` empty. The [Query language](../../api/query/syntax.md) can search by them:

```text
gps_lat >= 48.8 AND gps_lat <= 48.9 AND gps_lon >= 2.25 AND gps_lon <= 2.45
gps_lat IS NOT EMPTY
gps_lat IS EMPTY
```

## Rights & tags

Two authorship fields are extracted from EXIF primary IFDs:

- `artist` (**Artist**): Read from EXIF `Artist` on images and shared with the audio tag reader (`artist` on audio files).
- `copyright` (**Copyright**): Read from EXIF `Copyright`.

Plugins can read more EXIF tags than these 12 fields, into fields of their own or into tags.

### Tags from other programs

**Settings › General › Indexing & hashing › Read tags from pictures** also reads what programs such as Lightroom, digiKam, darktable or Windows saved in pictures and in the `.xmp` files beside pictures and videos. It is off by default and set for each library. Switched on, it starts with the files already in the library.

| In the file | In Curio |
|---|---|
| XMP `dc:subject`, IPTC keywords, Windows tags | Tags, added to those the asset has |
| XMP `xmp:Rating`, Windows rating | Rating, when the asset has none |
| XMP `dc:title`, IPTC title, Windows title | **Title** field |
| XMP `dc:description`, IPTC caption, Windows comments | Notes, when empty |

- An `.xmp` file counts more than the picture itself. `photo.jpg.xmp` counts more than `photo.xmp`.
- Hierarchical keywords become plain tags: `Animals|Dog` gives `Dog`.
- A tag, rating or note removed in Curio stays removed when the file is read again. Tags removed from the file stay in Curio.
- Curio never writes to the files. Switching the setting off keeps what was read.

## Audio & video

Four built-in readers extract audio and video metadata:

- **Audio tags**: Reads embedded tags across `mp3`, `wav`, `flac`, `ogg`, `oga`, `opus`, `aac`, `m4a`, `aiff`, `aif` and `wma`, also without FFmpeg:
    - Extracts `title` (**Title**), `artist` (**Artist**), `album` (**Album**), `album_artist` (**Album artist**), `composer` (**Composer**), `track` (**Track**), `disc` (**Disc**), `year` (**Year**) and `genre` (**Genre**, multi-value; splits `/` and `;` separators and strips numeric ID3 genre codes such as `(17)`).
    - Extracts `audio_identifiers` (**Audio identifiers**) from the MusicBrainz ids that programs such as Picard write.
    - Uses embedded cover art (front cover first, then any embedded picture, or `cover`, `folder`, `front` or `albumart` images beside the file) as the asset's thumbnail.
- **Audio encoding**: Reads audio container properties, including distinguishing AAC and ALAC inside `.m4a`:
    - Extracts `audio_codec` (**Audio codec**), `bit_rate` (**Bit rate (kb/s)**), `channels` (**Channels**) and `sample_rate` (**Sample rate (Hz)**).
- **Video recording**: Reads when and where a phone or a camera recorded an `mp4`, `mov`, `m4v` or `3gp`, also without FFmpeg:
    - Extracts `taken_at` (**Date taken**), `gps_lat` (**Latitude**), `gps_lon` (**Longitude**) and `gps_alt` (**Altitude**), the same fields photos use.
    - Files that show no sign of a phone or a camera get no date, as theirs is only when a program saved them.
- **Video tags and encoding**: Probes `mp4`, `mov`, `m4v`, `webm`, `mkv`, `avi`, `wmv`, `mpg`, `mpeg`, `mts`, `m2ts`, `ts`, `flv`, `f4v`, `3gp`, `ogv` and `ogm` using `ffprobe`:
    - Extracts `title` (**Title**), `artist` (**Artist**), `director` (**Director**) and `released` (**Released**, left out for recordings of a phone or a camera) from the tags in the file.
    - Extracts `video_codec` (**Video codec**), `audio_codec` (**Audio codec**), `frame_rate` (**Frame rate**, rounded to 3 decimal places), `bit_rate` (**Bit rate (kb/s)**, computed from file size and duration), `channels` (**Channels**) and `sample_rate` (**Sample rate (Hz)**).
    - Normalizes codec names across readers (`avc`, `avc1` and `h264` become `H.264`; `hevc`, `hvc1` and `h265` become `H.265`; `mp4a` becomes `AAC`) so filters list each codec once.

!!! note "Without FFmpeg"
    If Curio finds no [FFmpeg](../viewer/media.md), the video encoding reader skips video files instead of marking them as failed. Curio reads them by itself once it finds one.

## Fonts

The built-in font reader inspects the first face of `ttf`, `otf`, `ttc`, `otc`, `woff`, `woff2` and `dfont` files. Fields marked *Off by default* can be turned on in **Settings › Fields**:

| Field | Type | Notes |
|---|---|---|
| **Font style** (`font_style`) | Text | Style within the family (such as `Bold Italic`) |
| **Font weight** (`font_weight`) | Whole number (List filter) | `100` (thin) to `900` (black); `400` regular, `700` bold |
| **Font width** (`font_width`) | Single choice | 9 options from `Ultra condensed` to `Ultra expanded` |
| **Font category** (`font_class`) | Single choice | `Sans serif`, `Serif`, `Slab serif`, `Monospace`, `Handwriting`, `Display` or `Symbol` (inferred from font tables, name clues and glyph proportions) |
| **Scripts** (`font_scripts`) | Multiple choice | Writing systems supported by the font's glyphs |
| **Variable axes** (`font_axes`) | Multiple choice | Variable font axes such as weight or width |
| **Designer** (`designer`) | Text | Designer name table entry |
| **Font license** (`font_license`) | Text | Short SPDX-style name (such as `OFL-1.1`) or first sentence of the license entry |
| **Font family** (`font_family`) | Text | *Off by default.* Family name |
| **Glyphs** (`glyphs`) | Whole number | *Off by default.* Total glyph count |
| **Faces** (`font_faces`) | Whole number | *Off by default.* Number of faces inside a `.ttc`, `.otc` or `.dfont` collection |
| **Foundry** (`foundry`) | Text | *Off by default.* Manufacturer or foundry name |
| **Font version** (`font_version`) | Text | *Off by default.* Font version string |

See [Preview fonts](../viewer/fonts.md) for the interactive font viewer, specimen controls and **Font sample** column.

## Links & plugins

- **Web shortcuts**: Reads `.url` (Windows Internet Shortcut) and `.webloc` (macOS Property List) files and fills the asset's **URL** automatically when it is empty.
- **Plugin extractors**: Enabled plugins can add readers using PNG text chunk mappings, regex rules, JSON sidecar parsers, external programs or hidden plugin pages. Curio's optional AI generation plugin uses this for generation parameters. Plugin extractors also receive paths to any [grouped companion files](grouped-files.md) attached to the asset.
- **Precedence and text cap**: Built-in readers cap text values at `16 KB` to keep field indexes fast (plugins manage their own limits). When multiple readers fill the same key, the first reader in precedence order wins. Readers can also fill an asset's title, notes or URL when those fields are empty.

See [Register a metadata reader](../../plugins/contributions/extractors.md) to write a custom extractor.

## Indexing & rescan

Fields can be read for one asset or indexed for the whole library:

- **Inspect one asset on demand**: Selecting a single asset runs readers for switched-off fields on that file in memory and displays the results in the Inspector, marked **Not indexed**. Nothing is written to the database, and those values are not searchable until the field is turned on.
- **Enable indexing for searches**: Toggle a field on in **Settings › Fields** and choose **Scan now** to backfill existing files, or **Later** to index only new and changed files going forward.
- **Rescan selected assets**: Right-click selected assets and choose **More › Rescan metadata** to re-run active readers on those files. Manual overrides are preserved.
- **Rescan a group or field**: In **Settings › Fields**, click **Rescan** on any source card or expanded field row and choose **Missing only** or **Everything**. When a file's modification time changes on disk during a location scan, Curio re-queues metadata extraction automatically.
