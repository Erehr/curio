# Reader

Curio opens ebooks, PDFs and comic book archives in its built-in reader. It draws their covers, reads their bibliographic details and tracks reading progress.

<figure class="curio-shot" markdown>
![Curio's reader open in the middle of Moby-Dick with reading progress, toolbar and a strip of book covers](../../assets/screenshots/reader.png)
<figcaption>The reader showing an EPUB book with its reading progress, the Reader toolbar and a strip of book covers.</figcaption>
</figure>

## Formats

| Format | Extensions | In the reader |
|---|---|---|
| **Comics** | `.cbz`, `.cb7` | Double pages, continuous strip, page grid and right-to-left order; page count and ComicInfo metadata |
| **PDF** | `.pdf` | Text search, outline, page grid and appearance themes |
| **Ebooks** | `.epub`, `.fb2`, `.fbz`, `.mobi`, `.azw3`, `.azw`, `.prc` | Typography controls, table of contents and footnotes |

RAR comics (`.cbr`) aren't supported. Ebooks appear under the **Books** type in **Group by › Type**, the **Types** filter and the List **Type** column.

To get details and covers for EPUB files from online sources, add the optional **Book Metadata** plugin from [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins).

## Reading modes

Switch reading layouts from the Reader toolbar or single-key shortcuts (customizable in **Settings › Shortcuts**):

- **Double page** (++d++): Toggles two-page spread view for comics, magazines and wide screens.
- **Continuous** (++c++): Switches between paginated turns and continuous vertical scrolling.
- **Right to left** (++m++): Flips page order and progress slider direction for manga and RTL publications.

## Comics & grids

- **Fit modes** (++w++): Cycles through fit-to-page, fit-to-width, fit-to-height and actual size, or zooms in and out.
- **Page grid** (++g++) and **Grid style** (++s++): Opens a thumbnail overview of every page in a comic or PDF to jump to any spread or chapter. Clicking a page reads from there.

## Typography

Open the **Text** toolbar panel of an ebook or the **Theme** panel of a PDF, or cycle themes with ++k++:

- **Reflowable ebooks**: Choose installed system fonts, font size, line height, margins, column width, justification and reading color themes (light, sepia, dark or the active Curio theme). Turn off **Book styles** to read without the book's own style sheets.
- **PDFs**: Apply page color filters and inversion for dark-mode reading without modifying the PDF file.

Comics, picture archives, PDFs and ebooks each remember their own layout and theme on the device they are read on: every file of the same kind opens the way the last one was left there. **Right to left** also stays with the file, on every device. PDFs start in their original colors, ebooks in the Curio theme.

## Navigation

- **Contents**, **Bookmarks** and **Search**: Open from their toolbar buttons. **Contents** has no default key; set one in **Settings › Shortcuts**.
- **Chapter stepping**: Jump to the previous or next chapter with ++shift+bracket-left++ (`{`) and ++shift+bracket-right++ (`}`).
- **Bookmarks**: Toggle a bookmark on the current page with ++b++, and step between bookmarks with ++bracket-left++ and ++bracket-right++.
- **In-book search**: Press ++slash++ to search full text inside an open ebook or PDF and step between matches.
- **Links and footnotes**: Internal cross-references and popup footnotes open inline while keeping jump history.

## Progress & fields

Curio keeps the exact position and updates **Progress (%)** only while the asset's **Reading status** is **Reading**, which is set in the **Reading** widget. At the end the status becomes **Finished** and today's date is added to **Date read**. Any status other than **Reading** clears the position, so the asset opens from the start. Bookmarks are kept with every status.

The position is stored privately, so turning pages doesn't cause library change events. These fields are searchable:

| Field | Type | Notes |
|---|---|---|
| **Reading status** (`read_state`) | Single choice | `unread`, `want`, `reading`, `finished`, `dropped` |
| **Progress (%)** (`read_progress`) | Whole number | Updated during reading while the status is **Reading** |
| **Date read** (`read_date`) | One or more dates | Added on finishing, or by hand in the **Reading** widget |
| **Pages**, **Words** (`pages`, `words`) | Whole number | PDF or comic pages, printed pages or estimated at 1,500 chars/page |
| **Bibliographic metadata** (`title`, `author`, `publisher`, `language`, `isbn`, `identifiers`) | Text | Extracted from EPUB, OPF, PDF and ComicInfo |
| **Series**, **Number in series** (`series`, `series_index`) | Text + paired Decimal number | Sorting by **Series** breaks ties ascending by **Number in series** |
| **Published** (`published`) | Date | Publication date |
| **Genre** (`genre`) | Multiple choice | Displayed in the **Genres** widget, which audio and videos share |

The **Genres**, **Reading**, **Book** and **Series** widgets show these fields on the Reader screen and can be added to any other in the layout editor. The **Series** widget lists the series by number, then publication date, then title. Audio has an **Album** widget that lists the album by disc and track. Grouped files are listed in both when their own metadata names the same series or album.
