# Query fields

Every built-in field and alias recognized by Curio's query language, plus how custom and plugin fields work.

## Identifiers

| Field & aliases | Value type | Example |
|---|---|---|
| `name`<br>*Aliases:* `display`, `display_name` | Text (file name) | `name CONTAINS "poster"` |
| `filename`<br>*Aliases:* `file`, `file_name` | Text (file name) | `filename MATCHES "^IMG_\\d+"` |
| `ext`<br>*Aliases:* `extension`, `type`, `format` | Text (lowercase, without dot) | `ext IN (png, webp, avif)` |
| `kind`<br>*Alias:* `media` | Enum: `image`, `video`, `audio`, `document`, `code`, `link`, `archive`, `font`, `model`, `other` | `kind = code OR kind = link` |
| `mime` | Text (MIME type) | `mime STARTS WITH "video/"` |
| `id`<br>*Alias:* `uid` | Text (UUIDv7) or integer row ID | `id = "0194..."` |

## Media

| Field & aliases | Value type | Example |
|---|---|---|
| `size`<br>*Aliases:* `filesize`, `file_size` | Bytes or `kb`, `mb`, `gb`, `tb` | `size >= 10mb` |
| `width` | Integer (pixels; images and video) | `width >= 3840` |
| `height` | Integer (pixels; images and video) | `height BETWEEN 1080 AND 2160` |
| `aspect`<br>*Aliases:* `ratio`, `aspect_ratio` | Float or `w/h` fraction (±0.015 on `=`) | `aspect = 16/9` |
| `duration`<br>*Alias:* `length` | Seconds or `ms`, `s`, `m`, `h` | `duration <= 30s` |
| `animated`<br>*Alias:* `animation` | Boolean (`true`, `false`, `1`, `0`) for animated GIF, WebP and APNG | `ext = webp AND animated = true` |

## Times

| Field & aliases | Value type | Example |
|---|---|---|
| `created`<br>*Aliases:* `btime`, `ctime`, `date_created` | Date, DateTime or relative | `created = 2025` |
| `modified`<br>*Aliases:* `mtime`, `date_modified` | Date, DateTime or relative | `modified AFTER 2026-01-01` |
| `added`<br>*Aliases:* `imported`, `indexed`, `date_added`, `date_imported` | Date, DateTime or relative | `added WITHIN 14d` |
| `edited`<br>*Alias:* `updated` | Date or DateTime (last metadata edit in Curio) | `edited ON today` |

## Metadata

| Field & aliases | Value type | Example |
|---|---|---|
| `rating`<br>*Aliases:* `stars`, `star` | Integer `0` to `5` | `rating >= 4` |
| `favorite`<br>*Aliases:* `favourite`, `fav` | Boolean (`true`, `false`, `yes`, `no`, `1`, `0`) | `favorite = true` |
| `explicit`<br>*Alias:* `nsfw` | Boolean (`true`, `false`, `yes`, `no`, `1`, `0`) | `explicit = false` |
| `annotation`<br>*Aliases:* `note`, `notes`, `description`, `comment` | Text | `annotation IS NOT EMPTY` |
| `url`<br>*Aliases:* `source`, `source_url`, `link` | Text | `url CONTAINS "pixiv.net"` |
| `tag`<br>*Alias:* `tags` | Multi-value text (tag names) | `tags HAS ALL (sky, cloud)` |
| `tag_group`<br>*Alias:* `tag_groups` | Tag group names, UUIDs or numeric IDs; matches assets with any tag of the group or of the groups inside it | `tag_group = "Fanfiction"` |
| `tag_count`<br>*Alias:* `tagcount` | Integer (number of attached tags) | `tag_count = 0` |
| `folder`<br>*Aliases:* `folders`, `collection`, `collections` | Multi-value text (folder names, folder UUIDs or numeric IDs; includes subfolders) | `folder IN ("Concept art", Finals)` |
| `folder_color`<br>*Alias:* `folder_colour` | Hex `#rrggbb` or `"var(--accent)"` (direct folders only) | `folder_color = "#e5686b"` |

## Storage

| Field & aliases | Value type | Example |
|---|---|---|
| `path`<br>*Alias:* `folder_path` | Text (full file path on disk) | `path CONTAINS "RAW"` |
| `hash`<br>*Alias:* `content_hash` | Text (BLAKE3 content hash) | `hash IS NOT EMPTY` |
| `status`<br>*Alias:* `availability` | Enum: `ok`, `offline`, `missing` | `status = missing` |
| `root`<br>*Alias:* `location` | Location name or numeric root ID | `root = "NAS Photos"` |
| `deleted`<br>*Aliases:* `trash`, `trashed` | Boolean (whether the item is in Trash) | `deleted = true` |

## Colors

| Field & aliases | Value type | Example |
|---|---|---|
| `color`<br>*Alias:* `colour` | `#rrggbb`, `#rrggbb/<0-100>`, color name or `grayscale` | `color ~ #3b9160/70` |
| `shape`<br>*Alias:* `orientation` | `landscape`, `portrait`, `square`, `wide`, `tall` | `shape = portrait` |

## Parts

| Field & aliases | Value type | Example |
|---|---|---|
| `parts`<br>*Alias:* `part_count` | Integer (count of files grouped into the item) | `parts > 0` |
| `part` | Multi-value text (companion roles: `motion`, `edits`, `metadata`, `raw`, `preview`, `materials`, `buffers`, `user`) | `part = motion` (Live Photos) |

## Custom fields

Every user-defined, built-in reader and plugin custom field is queryable automatically:

- **By key**: `camera = "Sony A7 IV"`, `steps <= 12`, `font_weight >= 700`, `author CONTAINS "Le Guin"`.
- **By normalized label**: Spaces and hyphens in the field label map to `_` (case-insensitive), so `Model type` matches `model_type`.
- **Shadowing & `field.<key>`**: Built-in names take precedence over custom keys. When a custom key matches a built-in name or alias (`type`, `size`, `link`, `comment`), prefix it with `field.<key>` (for example `field.comment CONTAINS "approved"`).

## Operators

| Custom field type | Supported operators | FTS bare-word search |
|---|---|---|
| `text`, `url`, `file_ref` | `=`, `!=`, `CONTAINS`, `NOT CONTAINS`, `STARTS WITH`, `ENDS WITH`, `MATCHES`, `IN`, `NOT IN`, `IS [NOT] EMPTY` | `text` and `url` included |
| `integer`, `float` | `=`, `!=`, `<`, `<=`, `>`, `>=`, `BETWEEN`, `IN`, `NOT IN`, `IS [NOT] EMPTY`, `WITH` (when paired) | No |
| `boolean` | `=`, `!=` (`true`, `false`, `yes`, `no`, `1`, `0`), `IS [NOT] EMPTY` | No |
| `date`, `datetime` | `=`, `!=`, `<`, `<=`, `>`, `>=`, `BEFORE`, `AFTER`, `ON`, `BETWEEN`, `WITHIN`, `IS [NOT] EMPTY` | No |
| `single_select` | `=`, `!=`, `IN`, `NOT IN`, `CONTAINS`, `IS [NOT] EMPTY` | Yes |
| `multi_select` | `=`, `!=`, `IN`, `NOT IN`, `HAS ANY`, `HAS ALL`, `HAS NONE`, `CONTAINS`, `IS [NOT] EMPTY`, `WITH` (when paired) | Yes |
| `json` | `IS [NOT] EMPTY`, `CONTAINS` | No |

File-reading custom fields must have **`indexed: true`** (enabled in **Settings › Fields**) before they can be queried. Naming an unindexed file-reading field returns a validation error pointing to **Settings › Fields**.
