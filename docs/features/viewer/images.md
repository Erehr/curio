# Images

Curio's image viewer displays still pictures, pixel art, transparent assets, animations, Live Photos and camera RAW + JPEG pairs. A picture opens with its thumbnail and becomes sharp as soon as it is loaded, also while zooming in.

<figure class="curio-shot" markdown>
![Curio built-in image viewer with zoom controls, toolbar actions and Inspector](../../assets/screenshots/viewer.png)
<figcaption>Curio's image viewer showing asset index, zoom controls, viewer toolbar controls and Inspector metadata.</figcaption>
</figure>

To change pictures, add the optional **Editor**, **Converter** or **Upscaler** plugin from [**Erehr/curio-plugins**](https://github.com/Erehr/curio-plugins).

## Zoom & pan

Zooming runs from **10%** to **1000%**. Every notch of the wheel changes the size by the same proportion.

- **Fit to window**: Press ++ctrl+0++ or click **Fit** in the toolbar to fill the stage and recenter the picture, enlarging a smaller one. Pictures also open this way, except those under 512 px on the long edge, which open at their own size.
- **Actual size (1:1)**: The **Fit** button switches to **Actual size** once the picture fits, to view pixels at 100%. Change the opening default under **Settings › Preview › Image viewer › Default zoom** (**Fit** or **Original size**).
- **Step zoom**: Click **−** or **+** beside the zoom percentage, or press ++ctrl+equal++ or ++ctrl+minus++, to step through 10%, 25%, 50%, 75%, 100%, 125%, 150%, 200%, 300%, 400%, 600%, 800% and 1000%. Click the percentage to pick one of them, **Actual size** or **Fit**.
- **Smooth zoom**: Drag the zoom percentage right or up with either mouse button, use ++ctrl++ + mouse wheel, or right-drag up and down over the picture (160 px doubles or halves zoom at the pointer).
- **Pan**: Left-drag anywhere on a zoomed picture to pan, or set **Settings › Controls › Mouse wheel in the viewer** to **Pan**. The picture can't be dragged out of view.
- **Keep zoom across assets**: Turn on **Settings › Preview › Image viewer › Remember zoom** to preserve zoom level and pan position while stepping through assets.

!!! note "Resolution while zooming"
    Zoomed in, formats a browser can show, such as JPG and PNG, are shown from the file itself, and others from a preview of up to 8192 px.

## Scaling

Choose how Curio enlarges pixels above 100% in **Settings › Preview › Image viewer › Upscaling**:

- **Smooth** (default): Filtered interpolation suited to photographs and illustrations.
- **Pixelated**: Nearest-neighbor edges suited to pixel art, sprites, icons and UI screenshots.

## Backdrop

Inspect transparent PNG, WebP, GIF, AVIF and SVG assets against either the theme's solid background or a dark checkerboard pattern (24 px tiles).

- Set the default under **Settings › Preview › Image viewer › Transparency** (**Checkerboard** or **Solid**).
- The checkerboard is only behind the picture, so transparent margins can be told from the empty space around it.
- Press ++alt+g++ (or right-click and choose **Black and white**) to check tonal values across images and videos without modifying files.
- Fullscreen mode (++f11++) sets the stage backdrop to black (`#000`) and hides surrounding panels.

## Flip & rotate

Curio supports both temporary on-screen orientation checks and permanent file rotation:

- **Mirror horizontally**: Press ++h++ or click **Mirror** in the toolbar. Mirroring is visual only and resets on stepping to another asset.
- **Turn clockwise 90°**: Press ++r++ or click **Turn** in the toolbar. Behavior follows **Settings › Preview › Image viewer › Rotation**:
  - **View only**: Rotates the picture in the viewer without modifying the file on disk. Thumbnails and the Inspector keep the original orientation.
  - **Save to file**: Rewrites supported files on disk (`jpg`, `png`, `bmp` and still `webp`) and refreshes thumbnails and previews. Curio preserves JPEG EXIF and ICC profile blocks as well as PNG text chunks.

!!! warning "Read-only locations and unsupported formats"
    Saving rotation to disk requires write access and applies only to `jpg`, `png`, `bmp` and non-animated `webp`. Other formats and read-only locations stay view-only.

## Animations

Curio detects animated `gif`, `webp` and `apng` files from their headers when they enter the library:

- **Grid and Spectrum views**: Thumbnails show the static first frame by default and animate on hover. Switch **Settings › Controls › Animated images** from **Play on hover** to **Always play** for continuous animation.
- **Inspector preview**: Compact previews stay on the static first frame so hovering the Inspector never restarts playback in the main viewer.
- **Full viewer**: Opening an animated image loads the original file at full resolution.

## Live & RAW

When companion files are grouped into a still photo, dedicated toggle buttons appear in the viewer toolbar:

- **Live Photo**: When an Apple Live Photo `.mov` clip is grouped with its photo, hovering plays the clip in the grid. Clicking **Live Photo** in the viewer plays the motion clip over the still. Click the button again or double-click the clip to stop; playback respects the hover mute setting.
- **RAW / JPEG**: With **Settings › Grouped files › RAW + JPEG** enabled (**Show JPEG** or **Show RAW**), click **RAW / JPEG** to switch between the paired files. Middle-click, **Show in file manager** and **Open with default app** act on whichever file is currently shown.
