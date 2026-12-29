# Search

The toolbar search box (++ctrl+f++) finds assets by words in their names, folders, tags, notes, links and fields.

To find assets by what they show or by meaning, such as `blue car` for a picture named `IMG_1234`, add the optional **AI search** plugin from [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins). It has a view of its own and runs on the computer.

## Text search

Results narrow while typing:

- **Beginnings of words**: `land` finds `landscape`, `landing` and `land_01.png`.
- **Several words**: An asset has to match all of them.
- **Phrases**: `"blue sky"` finds the words in this order, next to each other.
- **Words to leave out**: `-draft` leaves out assets that `draft` would find, and `-"blue sky"` those with the phrase. To search for a word that starts with a hyphen, put it in quotes.

## Search fields

Click the search options button on the left side of the search box to choose where to look:

- **Name**
- **Folder Name**
- **Extension**
- **Tags**
- **URL**
- **Note**
- **Indexed custom fields** (text, choice and URL fields such as Prompt, Author, Title or Camera)

Turn off fields that bring up too much, such as **URL** or **Note**. While any field is off, words are also found inside longer ones: `scape` finds `landscape`.

## Scope

By default, searching narrows the active scope in the **Library** sidebar: **All**, **Favorites**, a **Folder** (respecting **Show subfolder contents**), a **Smart folder**, a **Location** or subdirectory, a **Tag** or **Trash**. Switch to **All** to search the entire library.

## Conditions

For conditions such as a rating, a size or a date, use the [Filter bar](filters.md). Its active chips and the search box apply together: pick **Types: Image** and a color swatch, for example, then type `character sketch`. Click **Lock filter** to keep the chips on when switching folders.

To keep a set of conditions, save it as a [filter preset or a smart folder](filters.md#presets). Scripts and AI assistants can search with Curio's [Query language](../../api/query/syntax.md).
