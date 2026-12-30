# Browser

[**Send to Curio**](https://github.com/Erehr/curio-extension) is Curio's browser extension for Chrome, Edge, Chromium-based browsers and Firefox (142+). It talks only to Curio on the same device, through its [Web API](../../api/connect/http.md).

```mermaid
sequenceDiagram
  participant Page as Web Page
  participant Ext as Send to Curio Extension
  participant Curio as Curio Desktop (127.0.0.1:41733)

  Page->>Ext: Gesture (Drag / Alt+Click / Context Menu / Shortcut)
  Ext->>Page: Dispatch curio:collect & read data-curio-* attributes
  Ext->>Curio: Send URL or uploaded file bytes
  Curio-->>Ext: Queued / Added asset IDs (deduplicated)
  Curio->>Curio: Download, index, generate thumbnail & notify
```

## Install & pair

### Chrome, Edge and Chromium

1. Download `send-to-curio-<version>.zip` from [**Erehr/curio-extension**](https://github.com/Erehr/curio-extension/releases) (or clone the repository) and extract it.
2. Open `chrome://extensions` (or `edge://extensions`) and turn on **Developer mode**.
3. Click **Load unpacked** and select the extracted extension folder. The manifest uses a fixed extension ID so paired tokens stay valid across reinstalls. Where a release includes a `.crx` package, Chromium browsers or policies that permit local CRX3 installs can load it directly.

### Firefox (142+)

- **Signed `.xpi` (standard Release Firefox)**: Download `send-to-curio-firefox-<version>-signed.xpi` from [**Erehr/curio-extension**](https://github.com/Erehr/curio-extension/releases), open `about:addons`, click the gear icon and choose **Install Add-on From File…**.
- **Unsigned `.xpi` (Developer Edition, Nightly, ESR or forks)**: Install `send-to-curio-firefox-<version>.xpi` via `about:addons` with `xpinstall.signatures.required` disabled.
- **Temporary install (development)**: Extract `send-to-curio-firefox-<version>.zip`, open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** and select `manifest.json`.

### Pair with Curio

1. Start Curio and enable the API in **Settings › API** (default port `41733`).
2. Open the extension's **Options** from the toolbar icon menu, verify the port and click **Connect**.
3. In Curio's pairing dialog, check that the verification code and browser name match the extension.
4. Choose whether to allow all libraries or specific ones, then click **Allow**.

On an Android phone the API is off until turned on. See [Save from a browser on the phone](../libraries/android.md#save-from-a-browser-on-the-phone).

Curio generates a token pinned to the extension's `chrome-extension://` or `moz-extension://` origin with `library.read`, `metadata.read`, `metadata.write`, `organize` and `files.write`. Inspect, rename, narrow or revoke it anytime in **Settings › API**. For manual setup, click **Other ways** in Extension Options and paste a token from **Settings › API**.

## Destinations

When the capture panel opens (in-page card, browser side panel/sidebar or popup window):

- **Library selector**: Pick any library on Curio's list, whether open in a window, running in the background or closed (Curio opens closed libraries in the background automatically). The panel starts at the library used last, unless a site rule or the page names another. Each library remembers its last-selected folders and tags. The icon is green for a library that can be used and orange for one that can't be reached.
- **Network libraries**: Listed after this computer's own. The extension sends to Curio on this device, which passes the asset on to the other computer. While that computer is off, the last known folders are shown and saves wait in the browser until it is back. That computer downloads the files, and needs the downloader plugin for **Save with downloader**. With **Send the site's cookies with a download** on, it gets the cookies for the download. With **Download through the browser** on, the browser downloads the file and sends it.
- **Folders**: Filter the folder tree by typing, pick from **Recently used** at the top or choose **All** to file without a folder. Select multiple folders if needed (the first becomes the primary managed directory on disk). Typing a new folder name offers **Create** when the token has `organize`.
- **Tags**: Uses Curio's tag picker grouping (**Starred**, **Recently used**, **Recommended** words from the title or filename, and tag groups). Click the pin icon to keep chosen tags across later saves.
- **Presets**: Save frequent library, folder and tag combinations under a named **Preset** in the panel footer for one-click recall.
- **Custom choice fields**: User-defined single-choice and multiple-choice fields appear in the panel automatically. Plugin-owned fields remain managed by their plugins.
- **Theme**: Follows Curio's default light or dark theme automatically. Enable **Use Curio's theme** in **Options › Panel** to match the active Curio theme.

## Capture modes

Send to Curio provides five capture gestures. Mix or toggle them in **Options**:

| Gesture | Behavior |
|---|---|
| **Right-click › Save to Curio** | Opens the capture panel prefilled with the picture, video, audio, file or link under the pointer. |
| ++alt++ + click | Saves the clicked image, video, audio or link directly to the destination without opening the panel (enabled by default; the page never sees the click). |
| **Drag card** (*Mode: Drag*, default) | Pull an image or link slightly to reveal a floating drop card with a drop zone and the folders of the library used last, or of the one a site rule or the page names. Drop onto a folder to save immediately, or onto the drop zone to open the full panel. Native draggable page UI (`draggable="true"`) stays untouched. |
| **Hover button** (*Mode: Button*) | Shows a small button in a configurable corner of images and videos above the minimum pixel size (default 48 px). Click it to open the panel. |
| **Toolbar button** | Opens a menu with **Open side panel** / **Open sidebar**, **Save page as link**, **Screenshot area**, **Screenshot**, **Mode** (*Drag* / *Button* / *None*) and **Options**. |

Send to Curio inspects what sits directly under the pointer. It detects images under transparent overlays, inside shadow DOM or iframes, the largest candidate in `srcset` or `<picture>`, CSS background images, inline SVGs, `<canvas>` elements and `blob:` images.

## Side panel & sidebar

- **Docked panel**: Choose **Open side panel** (Chrome/Edge) or **Open sidebar** (Firefox) from the toolbar button menu to keep Send to Curio docked beside the tabs with folder drop targets visible between saves.
- **Shortcuts**: Page shortcuts are editable directly under **Options › Shortcuts**; click **Browser shortcuts** to change the browser-managed toolbar shortcut:

| Default shortcut | Action |
|---|---|
| ++alt+d++ | Open save window for the current page or direct media |
| ++alt+shift+s++ | Save the asset under the pointer directly without opening the panel |
| ++alt+shift+c++ | Open the toolbar button menu |
| ++alt+shift+a++ | Screenshot a dragged area of the page (++escape++ cancels) |
| *(Unbound by default)* | Screenshot the visible tab area; save page link directly to All |

- Inside the panel, press ++ctrl+enter++ or ++enter++ to send, or ++escape++ to close.

## Links & screenshots

- **Save page as link**: Saves a `.url` bookmark and attaches a screenshot of the current tab as its thumbnail so logged-in or dynamically rendered pages show an exact preview. Uncheck **Save as link** in the form to save the screenshot itself as a PNG instead.
- **Screenshot / Screenshot area**: Captures a lossless PNG of the visible viewport or a dragged selection at the display's native pixel density. The file is named after the page title with the page URL saved as its source address.

## Site rules

### Full-res upgrades

For sites that serve downscaled thumbnails, Send to Curio tries the full-resolution URL first and falls back to the displayed image if the host declines:

- **Social and art sites**: X / Twitter (`name=orig`, and an animated GIF's MP4), Pinterest (`originals`, in whichever type the upload has), Reddit previews, Bluesky, Pixiv, ArtStation (`4k`), Behance, Dribbble, Danbooru, Gelbooru, Flickr (up to 1024 px), Tumblr, Imgur, Midjourney, RedNote (Xiaohongshu), Weibo, Douban, Huaban and Bilibili
- **GIFs and stock photos**: GIPHY, Tenor, Unsplash and Pexels
- **Shops**: Amazon, Shopify stores, Taobao, Tmall, 1688, AliExpress and JD
- **Publishing platforms**: WordPress (and Jetpack's `i0.wp.com`), Medium, Substack, Wix, Fandom wikis, Blogger and other Google-hosted pictures
- **Image services**: Next.js & Vercel image optimizers (`/_next/image`), `images.weserv.nl`, Cloudinary, imgix, Tencent Cloud and Qiniu (`imageMogr2`, `imageView2`), Aliyun OSS (`x-oss-process`) and Wikimedia Commons thumbnails
- **Bing Images**: the original picture a result points to, with the page it came from as its source

### Posts on known sites

On X, Instagram, Facebook, Pinterest, RedNote, TikTok, Reddit, YouTube and Bluesky, a saved picture or video takes the address of its own post as its source, not the address of the feed it was shown in, and pictures from X, Bluesky, Reddit, YouTube and RedNote are named after the post's author and text. Page attributes (`data-curio-*`) still come first.

### Custom rules

Configure ordered rules in **Options › Site rules**. Rules run top to bottom and match **All** or **Any** conditions:

- **Conditions**: **Site** (host or subdomain match, comma-separated), **Page URL**, **Page title**, **File URL**, **Extension** (text match or `/regex/flags`), **Type** (*Image*, *Video*, *Audio*, *File*, *Link*, *Page*) and **Width** / **Height** in pixels.
- **Actions**: Set **Library** and **Folders**, append **Tags**, extract up to 30 tags from the page using a **Tag selector** (CSS selector), enable **Use page destination** (trusting `data-curio-library` and `data-curio-folders` also for saves without the panel), force **Open panel** or **Stop processing rules**.

### Page metadata

Web pages can provide exact high-res URLs, titles, notes, tags, ratings, custom fields and suggested destinations through `data-curio-*` attributes (and Eagle's `eagle-*` aliases, enabled by default). See [Browser markup](../../api/connect/browser-markup.md).

## Downloads & auth

- **Direct Curio downloads (default)**: Public `http` and `https` URLs go to Curio's persistent download queue with the page's `Referer` (falling back to the required site `Referer` for known anti-hotlink CDNs such as `pximg.net`, `sinaimg.cn` and `hdslb.com`) and browser `User-Agent`.
- **Signed-in sites**: Enable **Send the site's cookies with a download** in **Options › Downloads** to attach the browser's cookies (including partitioned cookies) for that request only. Neither the extension nor Curio stores cookies. Alternatively, enable **Download through the browser** so the browser fetches the file with its active session and uploads the bytes to Curio (up to 44 MB inline, or up to 2 GB via file upload).
- **Page-only assets**: Screenshots, `blob:` URLs, `<canvas>`, inline `<svg>` and local or LAN addresses are always read by the browser and uploaded as bytes.
- **Streams (`.m3u8`, `.mpd`, MediaSource `blob:` videos)**: Streaming playlists have no single downloadable file. On the sites listed under [Posts on known sites](#posts-on-known-sites), the video's post goes to Curio's downloaders (such as the [Downloader plugin](https://github.com/Erehr/curio-plugins/tree/main/curio-downloader)'s `yt-dlp` and `gallery-dl`), which save it as a link when none takes the site; elsewhere the page is saved as a link.

## Queue & background

- **Offline queue**: If Curio is closed when something is captured, Send to Curio stores URLs (and immediately fetched bytes for screenshots and blobs) in browser IndexedDB up to 500 MB across browser restarts. Manage waiting captures under **Options › Queue**.
- **Open Curio in background**: Clicking **Open Curio** in the extension triggers `curio://open?background=1` and launches Curio into the system tray or menu bar so queued saves drain in the background. Disable browser launch links under **Settings › API › Open from the browser**.
- **Safe retries**: Every save is deduplicated so retrying after an unexpected close does not create duplicate assets.
- **Disconnect**: Click **Disconnect** in Extension Options to revoke the token in Curio and clear the token and cached library metadata from the browser.
