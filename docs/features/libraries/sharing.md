# Other devices

Open libraries of this computer in a browser on a phone, tablet or another computer, in the [Android app](android.md) or in Curio on another computer. The library stays where it is: the other device shows Curio's own window, reads thumbnails and files as it needs them and sends edits and new files back. A change shows within a moment in every open window, on this computer and on the others.

Sharing is off until turned on. While it is off, no other device can connect.

To have libraries available while this computer is off, keep them on a home server. See [Server](server.md).

## Turn on sharing

1. Open **Settings › Sharing** and turn on **Share libraries**.
2. Choose how devices reach this computer:
    - **Home network** lets devices on the same network connect.
    - **Secure address** is for a separate VPN service or proxy. See [Away from home](#away-from-home).
3. Under **Libraries**, turn on each library devices may open.

<figure class="curio-shot" markdown>
![Settings, Sharing: Share libraries on, a secure address, three shared libraries and a laptop, phone and tablet as devices](../../assets/screenshots/sharing.png)
<figcaption>Settings › Sharing with a secure address, three shared libraries and three devices. The port was changed here from the default 41735.</figcaption>
</figure>

Devices connect only while Curio is running. Turn on **Start with system** to have it start with the computer. With sharing on, closing the last window keeps Curio in the tray or menu bar even when **On close** is set to **Quit**. **Main menu › Quit Curio** ends it.

!!! note "Windows Firewall"
    The first time **Home network** is turned on, Windows may ask whether Curio may use the network. Allow private networks. If a device can't connect, check that Windows lists the network as private.

## Add a device

1. Choose **Add device** in **Settings › Sharing**. On a [server](server.md#commands), run `curio-server pair` instead.
2. Scan the QR code with the device's camera, or open the address shown in its browser and type the six-digit code. An Android device asks first whether to sign in with the browser or use the [Android app](android.md).

The code and the link are valid for five minutes and for one device. After five wrong codes the code stops working, while the link and its QR code stay valid. With one library shared the device goes straight to it, otherwise it shows the list.

A device signed in over the home network needs a new code after 30 days, since that connection isn't encrypted. A device signed in through an `https` address stays signed in.

To take a device's access away, choose **Remove** beside it. It loses what it has open within a second or two. The device can also sign itself out with **Main menu › Sign out**.

## Open a library of another computer

With Curio on both computers no browser is needed. The other computer's libraries are in the same list as local ones and open in the same windows.

1. On the computer with the library, turn on sharing and choose **Add device** in **Settings › Sharing**.
2. On the other computer choose **Library switcher › Add network library**, or **Add network library** on the Welcome screen.
3. Type the address shown on the first computer, such as `192.168.1.20`, and choose **Connect**. The port is needed only when it isn't 41735. If the sign-in link can be sent to this computer, paste it instead and skip the next step.
4. Compare the fingerprint shown on both computers and type the six-digit code. A different fingerprint means that another computer answered.

All libraries that computer shares join the list, marked with the computer's name. **Settings › Sharing › Network libraries** shows the added computers. Turn a library off there to leave it out of the list, or remove a computer to sign out of it.

<figure class="curio-shot" markdown>
![Library menu listing a local library and three libraries of Studio PC](../../assets/screenshots/library-switcher.png)
<figcaption>The Library switcher with a local library and three libraries of another computer.</figcaption>
</figure>

Unlike a browser over the home network, Curio always encrypts this connection, and the sign-in doesn't end after 30 days. It works at home, through a VPN and through a **Secure address**, and tries the addresses it knows until one answers. An address on the home network goes before a **Secure address**, also when a device comes home with Curio open.

A window on a network library does what a browser does, listed below, with its own settings, themes and window buttons. Also possible:

- Drop files and folders on it from this computer, or paste them.
- Copy or move assets and folders between it and other libraries, with their tags, folders, notes and fields. See [To and from another computer](transfers.md#to-and-from-another-computer).
- Save the files of several assets at once with **Download** in their menu.
- Open assets in windows of their own, and other libraries in windows beside it.

If the other computer can't be reached, the window says so, tries again every few seconds and offers other libraries. Switching to a library that can't be reached or opened leaves the current one open and says why, unless [a copy](#keep-a-copy-of-a-network-library) of it is kept, which opens instead.

## Keep a copy of a network library

Curio on a computer and the [Android app](android.md#use-a-library-offline) can keep a copy of a network library, for use on the road or while the other computer is off. Choose what to keep under **Settings › Sharing › Network libraries**, in **Keep a copy on this device** below the library:

| | What is kept | Without the other computer |
|---|---|---|
| **Off** | Files opened lately | Nothing |
| **Catalog only** | The database, all thumbnails and the assets [kept offline](#keep-offline) | Browsing, searching and viewing details, and opening the files kept |
| **Everything** | The same and every original | The same for every asset |

<figure class="curio-shot" markdown>
![Network libraries in Settings: one with a copy of everything, one with the catalog only and one without a copy](../../assets/screenshots/network-libraries.png)
<figcaption>Network libraries in Settings › Sharing, each with its own choice of what to keep.</figcaption>
</figure>

Before a copy is made, Curio shows how much space it takes. **Everything** leaves out files at the library's [locations](locations.md) that aren't in a folder of the library, unless **Include files at the library's locations** is on.

The copy is brought up to date every 20 seconds while a window shows the library, less often for very large libraries, every half hour otherwise, and at once with **Update now**. It follows the other computer in everything: what is deleted there for good is deleted here too. What is in the trash there stays in the trash of the copy.

!!! warning "A copy is not a backup"
    A copy protects against losing the other computer or its drive. It doesn't protect against deleting something by mistake, since the copy follows. Keep [backups](backup.md) as well.

While the other computer can't be reached, the window shows the copy. A notice says so for a few seconds, and an icon beside the library's name stays until that computer is back. The window then returns to it by itself. When the copy was last updated is shown in **Settings › Sharing**. Browsing, searching, viewing, [reading](#read-offline) and [editing details](#edit-offline) work. Everything else has to wait until that computer is back.

<figure class="curio-shot" markdown>
![A network library opened from its copy, with an icon beside its name and a notice that edits are sent later](../../assets/screenshots/offline-copy.png)
<figcaption>A network library opened from its copy while the other computer is off.</figcaption>
</figure>

### Keep offline

Right-click assets, a folder or a smart folder and choose **Keep offline** to have their files on this computer with **Catalog only**. If the library has no copy yet, this turns on **Catalog only**, and Curio first shows how much space that takes.

- The original files are copied in the background, and copying goes on after a lost connection.
- A folder or smart folder is followed: what is added to it later is copied too.
- A cloud icon on the card, or on the preview in **List**, shows what is kept, and is dimmed until the files are here.

Choose **Stop keeping offline** to let them go again, or see and remove everything chosen in **Settings › Sharing** under the library.

A file is copied again when its size or date changes. If a program edits a file without changing either, as some tag editors do when told to keep the date, Curio doesn't notice and the copy keeps the older version.

### Read offline

Books, comics and PDFs keep the place, bookmarks and [progress](../viewer/reader.md#progress-fields) without the other computer. Once it is back they are combined with what was read elsewhere, without asking:

- The most recent reading decides the place and the progress.
- Bookmarks set on either side stay, and removed ones stay removed.
- Finishing a book sets its status and adds the date to earlier ones.

### Edit offline

Possible without the other computer: changing names, notes, source links, ratings, **Favorite**, **Explicit** and fields, adding and removing tags, and putting assets in folders or taking them out. The changes show at once and are sent when that computer can be reached again. Moving assets to the trash, adding files and creating folders have to wait.

If a value was changed on the other computer as well, the change made here isn't applied and nothing is overwritten. The same goes when the asset or the folder was deleted there. Curio says so, and **Settings › Sharing** lists these changes under the library in **Changes not applied**, with both values:

- **Use mine** replaces the value in the library with the one set here.
- **Keep theirs** forgets the change made here.

If the library was restored from a backup, or opened by another version of Curio since then, the changes wait for **Send** or **Discard** there.

### Opened files

Files opened from network libraries stay on this computer, so they open faster the next time. Videos that were only previewed on hover aren't kept. When **Space for opened files** is full, the ones not opened for longest go first. Curio still asks the other computer whether a file has changed. Files kept offline don't count and are never removed this way. The space is 5 GB at first, or 1 GB on a phone.

### If the other computer is lost

A copy of **Everything** can be converted to a local library. Choose **Convert** below it in **Settings › Sharing**. Curio shows from when the copy is and how many files haven't been copied.

The new library is in the `Libraries` folder of Curio's data, on a phone [in the app](android.md#keep-a-library-on-the-phone), with its files, folders, tags and thumbnails, and stops following the other computer. As with every library that comes from another computer, auto-import is off and its locations have to be [located](locations.md) here. Plugins stored in the library folder aren't copied. If the other computer turns up again, there are two separate libraries.

## What a device can do

| | In the browser or a window on a network library |
|---|---|
| Browse, search, filter, sort, change the layout and theme | Yes. Layout, theme and shortcuts are kept on that device |
| View images, video, sound, documents, books, comics and 3D models | Yes. Formats the browser can't show are converted on this computer |
| Rename, rate, tag, annotate, organize in folders, use and empty the trash | Yes. Deleted copies go to the Recycle Bin of this computer |
| Add files, folders and links | Yes. See [Add files from a device](#add-files-from-a-device) |
| Download from links, find duplicates, rename many assets, compare pictures | Yes. The tools open over the library, or fill a small screen. See [Downloads from a device](#downloads-from-a-device) |
| Use plugins' windows, views, widgets and viewers | Yes, for most plugins. See [Plugins on a device](#plugins-on-a-device) |
| Copy or move assets to other libraries, with all their details | In a window of Curio, not in the browser. See [To and from another computer](transfers.md#to-and-from-another-computer) |
| Save files | Right-click one or more assets and choose **Download**. A browser may first ask whether several files are allowed. With a finger, open the asset and choose it from the menu at the end of the toolbar |
| Manage locations, backups, fields, plugins and settings of the library | On this computer |
| Open files in other programs, show them in the file manager, export | On this computer |

When two people change the same thing at the same time, the last change wins and every window shows it.

## On a phone or tablet

A phone shows the grid or one asset at a time. The button at the start of the toolbar brings the Library from the left and the one at its end brings the Inspector from below. To keep the Library's icons beside the grid, set **Library** to **Compact** in the **Display** popover: **Folders**, **Locations** and its other lists then open from below. A tablet has the same window as a computer. On both a finger does the following:

<figure class="curio-shot curio-shot--clear" markdown>
![A phone's browser showing a folder, an open picture, and three selected assets with the selection bar](../../assets/screenshots/browser-phone.png)
<figcaption>Curio in a phone's browser: a folder, an open picture and a selection with its bar.</figcaption>
</figure>

| | |
|---|---|
| Open an asset, a subfolder or a tag | Tap it. To select an asset or a subfolder with a tap instead, set **Settings › Controls › Tap on an asset or folder** to **Select**: another tap deselects it and a double tap opens it |
| Show or hide a folder's subfolders | Tap its icon or the arrow before it. Its name opens the folder |
| Select | Hold an asset, then tap others to add or remove them. Slide on without lifting the finger to select everything passed over. The bar at the bottom rates the selection, adds it to tags and folders and has its menu. Subfolders above the grid are selected the same way, one tap at a time. Pull the bar up to show the Inspector |
| Change the size of the cards | Pinch the grid, or use **Size** in the **Display** popover. The page grid of a comic or PDF is pinched too |
| Zoom a picture, or a page of a comic or PDF | Pinch it. A picture is also zoomed by tapping it twice, and fits the screen again when tapped twice. One finger moves it while it is larger than the screen |
| Next or previous asset | Swipe a picture, video or song sideways. Zoom a picture out and leave full screen on a video first. With **Settings › Controls › Click sides to navigate** on, a tap on the left or right third of a picture does the same (on a tablet, the left or right quarter), and in a comic, PDF or paged book it turns the page. With any other asset open, tap **Strip** in the toolbar and choose one below. A phone held sideways also has arrows in the toolbar |
| Play or pause a video or song | Tap it. In full screen a tap on a video shows or hides its controls |
| Show a video in full screen, or leave it | Tap it twice |
| Reach the rest of a full toolbar | Swipe along it |
| Turn the page of a book, comic or PDF | Swipe sideways, or tap the left or right third (on a tablet, the left or right quarter). A page larger than the screen moves with the finger |
| Close an open asset | Tap the arrow at the start of the toolbar, or go back |
| Show the Inspector on a phone | Swipe up on an open picture, video or song, or on a page of a book, comic or PDF that fits the screen |
| Open the menu of a folder in the Library, a tag, location, open asset or page | Hold it |
| Change the layout on a tablet | Choose **Main menu › Edit layout**, hold a widget and drag it. A **Full screen** button is among the widgets. A phone's layout is fixed |
| Show the options of a tool or plugin on a phone | Tap the button at the start of its bottom bar |

The browser's Back button, or its gesture, closes what is on top: a menu, a tool, the selection, the open asset. Then it goes back through the visited folders and views, and only then leaves the page. This also works on a computer.

If everything is too large or too small, change **Settings › General › Zoom**. It applies to that browser only.

Dragging assets, folders and tags needs a mouse. **Add to folders** in the bar does the same for assets.

## Add files from a device

- Click the **+** (**Add**) button in the sidebar header and choose **Import files** or **Import folder**.
- Drop files or folders from the device on the page, on a folder in the sidebar or on the open folder.
- Paste files, a picture or a link with ++ctrl+v++.

Files go to the folder shown, with their dates and, for a folder, its subfolders. A name already taken follows that library's **Existing files on import** setting. There is no size limit besides the free space on the library's drive.

A notice shows the progress and can stop it. After a lost connection, a restart of Curio or of the computer, sending goes on where it was as long as the page stays open. If the page was closed, choose the same files again within seven days: what already arrived isn't sent twice. Keep the screen of a phone on for large files, since a browser in the background may be paused.

## Downloads from a device

**+ › Import from links** and **Main menu › Downloads** open the library's [download list](../import/links.md), the same one as on the computer. The computer does the downloading, so a download goes on when the device is switched off.

- Downloader plugins switched on in Curio on the computer work from every device. Their choices, such as quality or format, can be changed from a device and apply to the computer's next downloads too.
- Options that are typed, such as API keys and extra program flags, switching a downloader on or off and **Max concurrent** stay on the computer.
- The device's own sign-ins aren't used. A site that asks for one works only as far as the computer can open it. The browser extension can [send the site's cookies](../import/browser.md#downloads-auth) with a save.

## Plugins on a device

Plugins switched on in Curio on the computer also work in the browser. A plugin's window opens over the library, or fills a small screen. Its views, viewers and Inspector widgets are where they are on the computer.

- On a computer or tablet open them with the **Plugins** button in the toolbar. On a phone choose **Main menu › Plugins**.
- For selected assets choose **Plugins** in their menu.
- The computer does the work, such as looking up a book on the internet or writing its file.
- Plugins that start programs or read files outside the library stay on the computer, and so do their settings and actions that don't open a window.

## When the connection is lost

If the connection is lost, the page keeps what it shows, says that the computer can't be reached and tries again by itself. This can take a minute when the network gives no sign, such as after a VPN dropped. Edits made in the meantime fail with a notice and are not kept for later. Once the computer is back, the page shows what changed there. Curio on another computer and the Android app can [keep a copy](#keep-a-copy-of-a-network-library) and show that instead.

## Security

- Only addresses of a home network, a VPN or this computer itself are answered. Curio opens no port in the router and uses no server on the internet.
- Curio on another computer recognizes this one by a certificate made here when sharing was first turned on, and connects to no other. Restoring Curio's settings folder keeps it. Without it, each computer has to be added again.
- Every device has a sign-in of its own. Curio keeps only its hash, in `sharing.json` beside its settings, never inside a library.
- Pages of other sites can't use a device's sign-in, and neither can plugins.
- The connection of a browser over **Home network** isn't encrypted. Someone on the same network could read what is sent, including the sign-in. Use it at home, not in a café or an office.

## Away from home

Curio can't be reached from the internet by itself, and its port shouldn't be forwarded in a router. Use a VPN or a proxy with a certificate:

- **Tailscale**: run `tailscale serve --bg 41735` on this computer and enter the `https://….ts.net` address it prints as **Secure address**. Only devices of the same Tailscale network can open it.
- **A reverse proxy on this computer**, such as Caddy or nginx: forward to `127.0.0.1:41735` with WebSockets, and pass `X-Forwarded-Host` and `X-Forwarded-Proto`. Caddy does both without further settings:

    ```text
    curio.example.org {
      reverse_proxy 127.0.0.1:41735
    }
    ```

**Home network** can stay off for both. A proxy on another machine isn't trusted with these headers, so run it on the computer with Curio.

## Troubleshooting

| Problem | What to do |
|---|---|
| **Can't start** beside **Share libraries** | Another program uses the port. Change **Port** in **Settings › Sharing** |
| The device's browser can't find the address | Check that both devices are on the same network, that **Home network** is on and that the firewall allows Curio. Guest networks often keep devices apart |
| "The computer with this library can't be reached" | The computer sleeps or Curio isn't running |
| "Another computer answers at its address" | The network gave the address to another device, or Curio's settings there were reset. In the second case remove the computer under **Network libraries** and add it again |
| "Not available offline" or "This file isn't available offline" | Only the library's catalog is on this computer. Choose **Keep offline** for the asset, or **Everything** for the library, while the other computer can be reached |
| "Update Curio" | The two computers have versions that don't work together. Update the one named |
| The device asks to sign in again | Its sign-in ended or was removed. Choose **Add device** again |

## Related

- [Windows](windows.md): Several libraries side by side, the tray and why one library folder can't be opened from two computers.
- [Web API](../../api/connect/http.md): Scripts and assistants on this computer, a separate service with tokens of its own.
