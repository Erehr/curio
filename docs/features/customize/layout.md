# Layout

Curio organizes its window in four levels: **window orientation**, **screen**, **zone** and **widget**. Each orientation (Landscape or Portrait) holds per-screen layouts of zones (**Toolbar**, **Filter bar**, **Library**, **Inspector**) filled with draggable widgets. Open **Display button › Edit layout** or **Main menu › Edit layout** to rearrange controls.

## Screens

- **Landscape and Portrait layouts**: Curio stores one layout for landscape windows and one for portrait windows, switching automatically when resized past a square aspect ratio. Choose from built-in presets (**Default**, **Vertical**, **Focus**, **Minimal**, **Compact**, **Merged**, **Split**) or duplicate a layout in **Settings › Layout**.
- **Per-screen layouts**: Switch **Screen** in **Edit layout** to tailor **Main**, **Folder**, **Tags**, **Image**, **Video**, **Audio**, **Other files**, **Fonts**, **Reader**, **3D models** and plugin viewers. The **Library** sidebar is shared across screens.
- **Inspector by kind**: The Inspector of a kind's screen shows both when items of that kind are selected in the grid and when one is open in the viewer; a selection of several kinds shows the widgets their screens share. Viewer widgets placed there, such as **Contents**, **Bookmarks** and **Search in file**, show only while the viewer is open.
- **Phones and other devices**: A phone's screen has a fixed layout of its own. Browsers on computers and tablets keep the layout set there on that device. See [Other devices](../libraries/sharing.md#on-a-phone-or-tablet).
- **Per-library layouts**: Enable **Settings › Layout › Per-library layout** to save layouts, view mode, sort, the filter bar and pinned filters in each library's `layout.json` file instead of sharing one layout across libraries.

<figure class="curio-shot curio-shot--clear" markdown>
![Curio in the browser of a tablet held upright, with the Inspector below the grid](../../assets/screenshots/browser-tablet-upright.png)
<figcaption>The Vertical layout in the browser of a tablet held upright, with the Inspector below the grid.</figcaption>
</figure>

## Docking

In **Settings › Layout**, click **Edit** on a layout to set its panel positions:

- Dock the **Library** sidebar on the left or right.
- Dock the **Inspector** on the right, on the left, **Under the grid**, as a **Library tab** or **Below the Library** with a divider. Under the grid, choose single column, grid, masonry or single row.
- Show or hide the window's minimize, maximize and close buttons in **Settings › General › Window buttons** for extra toolbar width.

## Panel states

Cycle the **Library** sidebar with ++ctrl+b++, cycle the **Inspector** with ++ctrl+alt+b++ or toggle both with ++tab++:

| State | Behavior |
|---|---|
| **Full** | Shows the full panel at the width it was dragged to. |
| **Compact** | Shows a slim icon rail with tooltips. Hovering or clicking **Folders**, **Smart Folders**, **Tags** or **Locations** opens flyout menus that support drag and drop. In compact Inspector mode, each widget opens as a flyout from its icon. |
| **Hidden** | Hides the panel until recalled by shortcut, toolbar button or edge hover. |
| **Edge hover** | Reveals a hidden sidebar when the pointer rests against the window edge (toggle in **Settings › Layout**). |

## Widgets

In **Edit layout** mode, placed widgets show drag handles and remove (`×`) buttons while the palette lists all available widgets:

- **Add**: Drag any widget from the palette into the **Toolbar**, **Filter bar**, **Library** or **Inspector**. The same widget can be placed more than once.
- **Move or reorder**: Drag placed widgets within a zone or across zones.
- **Remove**: Click a widget's `×` button or drag it back onto the **Edit layout** window.
- **On a tablet**: Hold a widget, then drag it. A tap on a placed widget shows its `×` button. Swiping scrolls the palette and the sidebars.
- **Adaptive rendering**:
  - **Inline widgets** (Search, Filters, Breadcrumb, Back and forward, Thumbnail size, Zoom) stay inline inside bars.
  - **Panel widgets** (Preview, Rating, Tags, Folders, Properties, Summary, Spectrum map and plugin widgets) span the width of sidebars and collapse to popup icons inside toolbars or compact rails.
  - **Buttons** (Menu, Add, Switch library, Actions and plugin windows) stay compact buttons in every zone.
- **Full screen**: This button is available in a browser and in the Android app on a tablet. It hides the bars of the browser or of Android and keeps Curio's own.

## Spacers & pins

Use layout parts from the **Edit layout** palette to align controls and pin sidebar sections:

- **Row**: Groups multiple icon buttons on one horizontal line inside a vertical sidebar.
- **Gap**: Adds fixed spacing equal to one row or icon width.
- **Elastic gap**: Expands to fill remaining space, pushing later widgets to the right end of a toolbar or the bottom of a sidebar.
- **Separator**: Draws a thin divider line (vertical in toolbars and rows, horizontal in sidebars). Separators appear only where placed.
- **Pinned top & bottom**: Move the sidebar pin dividers to keep top or bottom widgets fixed while the middle section scrolls.

## Plugin widgets

- **Custom fields & plugins**: Every custom field, plugin sidebar or Inspector widget, user action and plugin window button appears in the **Edit layout** palette.
- **Plugin views**: A new plugin's views, such as a map, are placed in the **Library** sidebar after the built-in ones. One removed there doesn't come back by itself.
- **Viewer toolbars**: Switch to a viewer screen (such as **Image**, **Fonts**, **Reader** or **3D models**) in **Edit layout** to rearrange built-in viewer controls alongside plugin toolbar controls.

## Reset

- Click **Reset** in **Edit layout** to restore the active screen and orientation to defaults.
- Click **Done** or press ++escape++ to exit layout editing.
