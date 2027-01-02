# Shortcuts

Inspect, rebind or clear every shortcut in Curio under **Settings › Shortcuts**, including viewer controls, user actions and plugin shortcuts.

On macOS, `Ctrl` shortcuts map to `Cmd` (`⌘`) and `Alt` shortcuts map to `Option` (`⌥`). **Move to Trash** defaults to `Cmd+Backspace` (`⌘⌫`) on macOS.

## Main window

| Action | Default shortcut |
|---|---|
| Cycle Library sidebar | ++ctrl+b++ |
| Cycle Inspector | ++ctrl+alt+b++ |
| Toggle both panels | ++tab++ |
| Filter Library sidebar | ++ctrl+alt+f++ |
| Search | ++ctrl+f++ |
| Toggle Filter bar | ++ctrl+shift+l++ |
| Clear filters | ++ctrl+shift+backspace++ |
| Settings | ++ctrl+comma++ |
| Switch library | ++ctrl+shift+o++ |
| Back / Forward | ++alt+left++ / ++alt+right++ |
| All / Uncategorized / Untagged | ++ctrl+1++ / ++ctrl+2++ / ++ctrl+3++ |
| Recently used / Random | ++ctrl+4++ / ++ctrl+5++ |
| Tag manager / Trash | ++ctrl+6++ / ++ctrl+7++ |
| Grid / Justified / Masonry / List / Spectrum | ++ctrl+shift+1++ … ++ctrl+shift+5++ |
| Zoom thumbnails or viewer in / out | ++ctrl+equal++ / ++ctrl+minus++ |
| Scroll to top / bottom | ++home++ / ++end++ |
| Page up / down | ++page-up++ / ++page-down++ |
| Expand / collapse all folders | ++slash++ |
| Preview | ++space++ |
| Open with default app | ++shift+alt+o++ |
| Show in file manager | ++shift+alt+r++ |
| Open in new window | ++shift+alt+w++ |
| New folder / New subfolder | ++ctrl+shift+n++ / ++shift+alt+n++ |
| Rename / Batch rename | ++f2++ |
| Copy files / Copy file path | ++ctrl+c++ / ++shift+alt+c++ |
| Copy tags / Paste tags | ++ctrl+shift+c++ / ++ctrl+shift+v++ |
| Paste files, image, link or path | ++ctrl+v++ |
| Select all | ++ctrl+a++ |
| Export files | ++ctrl+shift+s++ |
| Duplicate | ++ctrl+d++ |
| Delete / Move to Trash | ++delete++ (macOS: ++cmd+backspace++) |
| Add tags / Tags picker | ++ctrl+k++ / ++t++ |
| Add to folders / Folders picker | ++ctrl+shift+d++ / ++f++ |
| Add to last folder | ++alt+d++ |
| Rate 0–5 stars | ++0++ … ++5++ |
| Actions menu | ++g++ |
| Toggle favorite / Toggle explicit | *(Unbound; bind in Settings)* |
| Black and white | ++alt+g++ |
| Thumbnail from file | ++ctrl+shift+t++ |
| Quit Curio | ++ctrl+q++ |

## Viewer

| Input | Action |
|---|---|
| ++left++ / ++right++ (or ++up++ / ++down++) | Previous or next asset in results |
| ++page-up++ / ++page-down++ | Previous or next file inside a manually grouped asset |
| ++escape++ / **Back** | Close viewer and return to the grid |
| ++ctrl+equal++ / ++ctrl+minus++ / ++ctrl+0++ | Zoom in, zoom out or fit / actual size (text viewer: reset to 100%) |
| ++r++ / ++h++ | Turn view 90° / Mirror horizontally |
| ++m++ / ++alt+z++ / ++l++ | Text viewer: cycle Markdown view (Rendered, Source, Side by side), wrap lines or toggle line numbers |

## Media

| Input | Action |
|---|---|
| ++space++ | Play or pause |
| ++ctrl+up++ / ++ctrl+down++ | Volume ±10% |
| ++ctrl+right++ / ++ctrl+left++ | Skip forward or back (1/10 of length, up to 5 seconds) |
| ++bracket-right++ / ++bracket-left++ | Faster or slower playback speed (0.25×–5× video, 0.5×–2× audio) |
| ++comma++ / ++period++ | Step 1 frame back or forward (`Alt+,` / `Alt+.` for 10 frames) |
| ++alt+c++ / ++alt+s++ | Copy current video frame / Save frame as image |

## Specialized viewers

Plugin and specialized viewer shortcuts work only while that viewer is open and take priority over global grid shortcuts:

- **Fonts viewer**: ++s++ (Sample text), ++w++ (Waterfall), ++y++ (Glyphs).
- **Reader viewer**: ++b++ (Bookmark), ++bracket-left++ / ++bracket-right++ (Previous / next bookmark), ++shift+bracket-left++ / ++shift+bracket-right++ (Previous / next chapter), ++slash++ (Search), ++d++ (Double page), ++c++ (Continuous), ++m++ (Right to left), ++w++ (Fit), ++g++ (Page grid), ++s++ (Grid style), ++k++ (Next theme), ++equal++ / ++minus++ / ++0++ (Text size / zoom).
- **3D models viewer**: ++f++ (Fit), ++g++ (Floor grid), ++e++ (Edges), ++t++ (Textures), ++s++ (Next shading).

## Tools

- **Duplicates window**: ++up++ / ++down++ moves between groups, ++space++ toggles group inclusion, ++1++–++9++ keeps a member, ++ctrl+enter++ scans or moves copies to Trash and ++escape++ closes the window.
- **Filter bar checklists**: Left-click, ++space++ or ++enter++ includes a value. Right-click or ++shift+enter++ excludes it. Middle-click any active filter chip to clear it.
- **Inspector chips**: Middle-click a tag or folder chip, or click its hover `×` button, to remove it.
- **Dialogs**: Global window shortcuts pause while a dialog is open. Press ++escape++ to close the dialog.

## Mouse

Configure pointer and wheel behavior in **Settings › Controls** and **Settings › Preview**:

| Input | Configurable behavior |
|---|---|
| **Mouse wheel in the viewer** | **Previous / next item** *(default)*, **Zoom** or **Pan**. ++ctrl+wheel++ always zooms; in Spectrum, the wheel zooms about the pointer without Ctrl. Over video and audio it always goes to the previous or next item, except over the timeline (skips up to 5 s) and the volume button (changes the volume). |
| **Mouse side buttons** | **Back / forward** *(default)*, **Previous / next item** or **Nothing** (**Settings › Controls**). |
| **Double-click in the viewer** | **Zoom / full screen** *(default)*: original size or fit for pictures, fullscreen for videos. **Close viewer** closes it over pictures, videos and audio. |
| **Right-click drag to zoom** | Drag up or down in the viewer to zoom (toggle in **Settings › Controls**). |
| **Click sides to navigate** | A click on the left or right quarter of a picture goes to the previous or next asset, and in a comic, PDF or paged book it turns the page (off by default). |
| **Middle click** | **New window** *(default)*, **Open with default app** or **Nothing**. It acts when the button is released without moving: hold and drag in the grid or list to scroll, faster with more distance (in Spectrum, the drag pans). |
| **Space** | **Toggle viewer** *(default)*, **Hold to preview**, **Play / pause** or **Scroll**. |

## Rebind

In **Settings › Shortcuts**:

1. Click a shortcut cell and press the key combination. Press ++escape++ to cancel recording.
2. Click the clear (`×`) button beside a shortcut to leave it unassigned.
3. Click **Reset all shortcuts** to restore defaults.

Each global shortcut belongs to one action. Assigning a key already in use transfers it to the new action and names the displaced action. Any remaining conflict is marked in the list. ++backspace++ and ++delete++ can be bound like any other key.

## Actions & plugins

- **Custom actions**: Every reusable action from [Build reusable actions](../organize/actions.md) appears in its own group in **Settings › Shortcuts**.
- **Plugin actions & viewer keys**: Each enabled plugin's actions and viewer shortcuts appear in dedicated groups. If a plugin default collides with an existing shortcut, it stays unassigned until bound. Plugin tooltips and pages update automatically to display custom bindings.
