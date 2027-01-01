# Spectrum

**Spectrum** arranges assets on a color wheel, by hue around it and by lightness from the middle outward, so similar colors are close together.

<figure class="curio-shot" markdown>
![Curio Spectrum 2D color map arranging photographs radially by dominant hue and lightness alongside the minimap](../../assets/screenshots/spectrum.png)
<figcaption>Spectrum arranging a folder of photographs by dominant hue and lightness, with the viewport minimap in the Inspector.</figcaption>
</figure>

## Open

Switch to **Spectrum** from the **Display** popover or its toolbar shortcut in any scope: **All**, **Favorites**, a **Folder**, a **Smart folder**, a **Location** or search results.

- Spectrum respects active **Filter bar** filters and the **Search** query.
- When **Show subfolders** is on, subfolder cards form a centered 4:3 cluster inside a ring at the center of the wheel. Cards are ordered by cover color (or folder color) to match the surrounding hues.
- Toggle **Show subfolder contents** in the **Display** popover to switch between direct assets and recursive subfolder contents.

## Color map

- **Direction**: The hue of an asset's palette, with red on the right. Strong colors count more than grays. Hues with many assets take up more of the wheel.
- **Distance from the middle**: Lightness. The lightest assets are in the middle by default. To have the darkest there, choose **Dark in the middle** beside **Sort by** in the **Display** popover.
- **Zoom and pan**:
  - **Mouse wheel**: Zooms around the pointer without holding ++ctrl++.
  - **Middle-click drag**: Drag with the middle button, drag empty canvas or use scrollbars to pan on both axes.
  - **Arrow keys**: Move selection to neighboring assets in 2D space, panning only as far as needed to reveal off-screen selections.
  - **Minimap**: Shows the viewport across the full color map. Click it to jump to another cluster in large libraries.

## Inspect & open

Spectrum supports the same selection, preview and drag-and-drop actions as Grid view:

- **Single click**: Selects an asset or subfolder card and loads its metadata and palette in the **Inspector**. Use ++ctrl+click++ to toggle multi-selection.
- **Double-click or ++enter++**: Opens the asset in the viewer or opens a subfolder.
- **Hover playback**: Resting the pointer on video, audio, YouTube links, Live Photos or animated images plays previews inside Spectrum, including video scrubbing and audio waveform seeking. Panning or dragging stops playback.
- **Drag and drop**: Drag assets from Spectrum onto sidebar folders, tags, centered subfolder cards or external apps. Assets flagged **Explicit** stay blurred in Spectrum as in Grid view.

## Missing palettes

Assets without a color palette aren't shown. The **Spectrum map** in the Inspector says how many there are. Newly added assets appear once their thumbnails and palettes are made.

## Refresh

- If an asset's thumbnail changed or its color position looks wrong, right-click it and choose **More › Refresh colors** (or call [`item.refreshPalette`](../../api/operations/item-files.md#item-refreshpalette)).
- On libraries with tens of thousands of assets, narrow the view with **Types**, a **Folder**, a **Tag** or **Color** filter.
