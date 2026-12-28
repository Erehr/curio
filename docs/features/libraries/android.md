# Android app

Keep a library on an Android phone or tablet, with its photos where they are, open the libraries of other computers, and read them without a connection. For those the app needs Curio on a computer, or [Server](server.md), with sharing turned on.

<figure class="curio-shot curio-shot--clear" markdown>
![The Android app with a folder's grid, and with a photo open above the strip](../../assets/screenshots/android-photos.png)
<figcaption>The Android app: a folder's grid, and an open photo with the strip below it.</figcaption>
</figure>

It shows the same window as a [browser on a phone](sharing.md#on-a-phone-or-tablet) and does the same with a finger. Unlike a browser it:

- Encrypts the connection at home too, and stays signed in for longer than 30 days.
- Lists the libraries of several computers together.
- Keeps assets or whole libraries on the phone, to use [without a connection](#use-a-library-offline).
- Appears where other apps offer **Share**, and goes on sending when it is closed.

The app needs Android 10 or later on an arm64 phone.

## Install

1. Download `Curio-<version>-android-arm64.apk` from [**GitHub Releases**](https://github.com/Erehr/curio/releases) on the phone and open it.
2. Allow the browser or file manager to install apps when Android asks.

To update, open a newer APK. Libraries, computers, settings and files still waiting to be sent stay. Curio doesn't check for updates.

### Permissions

Android asks when something first needs a permission. To allow one later, open Android's settings for the app.

| Android asks for | When | Without it |
|---|---|---|
| Access to all files | Creating or opening a library on the phone, using Auto-Import or choosing **All files** for a location | None of these work |
| Photos and videos | Choosing **Photos and videos, read-only** for a location | Curio can't show the photos |
| Nearby devices, on Android 17 and later | Adding a computer | Curio can't reach computers on the network |
| Camera | Choosing **Scan QR code** | Type the address and the code instead |
| Install unknown apps | Opening an `.apk` file with **Open with default app** | The app isn't installed |
| Notifications | Sharing files with Curio or turning on **Enable API** | Curio works, but Android doesn't show what was added |

## Keep a library on the phone

Choose **New library** and its name. The library is a folder like one of a computer's, `Documents/Curio/<name>.curio`, unless another folder on the phone or a memory card is chosen. Android asks for access to all files.

The library and its backups stay when Curio is uninstalled, and the folder can be copied to a computer. Thumbnails are kept in the app and made again when needed. After installing Curio again, or to open a library copied from a computer, choose **Open library folder**.

**Settings › Storage › Move library** moves it to another folder. In the list of libraries, **Remove from list** leaves the folder where it is and **Delete library** deletes it.

Files come into the library from **Import files** and **Import from links** in the **Add** menu, and from **Share** in other apps. Imported files are copies and take up space beside the originals. To use photos without copying them, add their folder as a location.

Android has no [hard links](storage.md#hard-links), so an imported file is in only one of its library folders on the phone, while Curio shows it in all of them. A computer that opens the library adds the others.

### Photos where they are

**Add location** lists the folders with photos and videos, such as Camera, Screenshots and Downloads, and **Other folder** takes any folder. The photos appear in the library and stay in their folders. Sorting them into library folders, tagging and rating them doesn't change the files or take up space.

<figure class="curio-shot" markdown>
![Add location on Android with the folders Downloads, Camera, Screenshots and Documents and their number of photos](../../assets/screenshots/cutout-add-location.png)
<figcaption>Add location on a phone, with the number of photos and videos in each folder.</figcaption>
</figure>

The first time, choose the access:

| Access | Android permission | In Curio |
|---|---|---|
| **All files** | Access to all files | View, rename, move, rotate and delete photos and other files |
| **Photos and videos, read-only** | Photos and videos | View and organize photos and videos. Files can't be changed, and other files such as documents aren't shown |

With access to selected photos only, Curio shows just those. **Settings › Storage** sets the access for each location and asks for access to all files when it is needed.

Curio picks up photos taken, edited, renamed, moved or deleted in other apps while it is open and when it starts. If the permission is revoked, the location goes offline. Its assets keep their tags and folders until access is granted again.

### Import new files automatically

**Settings › Auto-Import** brings new files from folders on the phone into the library, such as Downloads or the folder another app saves its pictures in. Choose **Add folder**, set what happens to the files, then switch the folder and **Auto-import service** on. It needs access to all files and has the same [options and rules](../import/auto.md) as on a computer.

Curio checks the folders while the app is [open or kept running](#in-the-background). **Move into library** takes the files out of their folder, so galleries and other apps no longer show them. To keep photos where they are, add the folder as a location instead.

### Videos and HEIC photos

Android's own decoders draw thumbnails and read lengths, sizes and encodings, so videos and photos have what they have on a computer. Photos in HEIC open sharp and can be zoomed. If a library was on the phone before the app could do this, the missing thumbnails are made while the app is open.

What the phone itself can't decode has a file icon instead of a thumbnail, such as `wmv` and `flv` videos on most phones and `exr` and `jxl` pictures. So do 3D models and fonts. Curio on the phone doesn't convert videos. One the player can't show says so, and **Download** saves it where another app can open it.

### Deleting photos

**Delete** puts an asset in the library's trash. A photo in a location stays on the phone until it is deleted there permanently or the trash is emptied:

- With **Full** access to the location, the photo moves to Android's trash for 30 days, where the gallery shows it. A photo restored there returns to the library as a new asset.
- In other locations, only the asset is removed. The photo is kept.
- Files imported into the library are deleted immediately.

### Backups

**Settings › Backup** backs up the library's database, with tags, folders and notes, but not files. Automatic ones are made while Curio is open or kept running. Backups are kept inside the library until another **Backup folder** on the phone is chosen.

## Add a computer

1. On the computer turn on sharing and choose **Add device** in **Settings › Sharing**. See [Other devices](sharing.md#add-a-device).
2. In the app choose **Add network library**, then **Scan QR code** and point the camera at the code on the computer. Or type the address shown there, compare the fingerprint and type the six-digit code.

Or open the sign-in link in the phone's browser and choose **Use the Curio app** there, or share the link with Curio from another app. The app then shows the address and waits for **Connect**.

On Android 17 and later, Android asks whether Curio may find and connect to nearby devices, which means the computers on the network. If that was refused, choose **Open Android's settings** in the app and allow **Nearby devices** under **Permissions**.

The app starts with the library used last. If it can't be opened, choose **Try again** or **Choose another library**.

<figure class="curio-shot curio-shot--clear" markdown>
![The Android app's list of local and network libraries, and the sidebar of a network library](../../assets/screenshots/android-libraries.png)
<figcaption>Local and network libraries in the app, and the sidebar of a network library.</figcaption>
</figure>

**Settings › Sharing** in the app lists the added computers. Remove one there to sign out of it.

## Use a library offline

Keep books, comics, music or pictures on the phone while it can reach the computer, then open them on a flight or while the computer is off. It works as in [Curio on another computer](sharing.md#keep-a-copy-of-a-network-library):

- For some assets, select them and choose **Keep offline** in the menu of the bar at the bottom. For a folder or smart folder, hold it.
- For a whole library, open **Settings › Sharing** and set **Keep a copy on this device** below it to **Catalog only** or **Everything**.

<figure class="curio-shot curio-shot--clear" markdown>
![Dialog on Android that keeps the folder Photography offline, with the space it takes](../../assets/screenshots/android-offline.png)
<figcaption>Keeping a folder offline.</figcaption>
</figure>

Without the computer the app opens the library from its copy, also right after it was started. A notice says so for a few seconds, and an icon beside the library's name stays until the computer is back. Assets [kept offline](sharing.md#keep-offline) have a cloud icon. Other files show **Not available offline**. Places in books, bookmarks, ratings, tags and other details are sent to the computer once it can be reached again.

On the phone:

- **Copies are fetched and kept up to date, and changes made offline are sent, only while the app is open.** For a large copy, leave the app open until it is done, or turn on [the API](#in-the-background).
- **Mobile data isn't used for copies** unless **Settings › Sharing › Use mobile data for offline copies and Auto-Transfer** is on. A Wi-Fi network marked as metered in Android counts as mobile data. Changes made offline and transfers started by hand always use it.
- Copies are in the app's own storage, which Android doesn't clear by itself and doesn't back up. Uninstalling the app or clearing its storage deletes them. Clearing only its cache doesn't.
- Copying stops while the phone has less than 256 MB of free space.
- Removing a computer in **Settings › Sharing** deletes the copies of its libraries.
- If the computer is lost, a copy of **Everything** can be [converted to a local library](sharing.md#if-the-other-computer-is-lost) in `Documents/Curio`. This needs as much free space as the copy takes, and the copy is removed at the end.

## Copy and move to another library

Select assets and choose **Copy to another library** or **Move to another library** in the menu of the bar at the bottom. For a folder, hold it. The list has the libraries on the phone and those of every added computer. It works as [on a computer](transfers.md#to-and-from-another-computer).

A move removes the original once the transfer is verified. With **Full** access to its location, the photo moves to Android's trash for 30 days. In other locations, only the asset is removed and the photo is kept.

### Transfer new photos automatically

**Settings › Auto-Transfer** sends new photos to a library on a computer while the app is open or [kept running](#in-the-background). See [Photos from the phone](auto-transfer.md#photos-from-the-phone).

## Send files from other apps

1. Choose **Share** in a gallery, browser or file manager, then **Curio**.
2. Choose the library, on the phone or on a computer, and a folder if that library is open.
3. Choose **Add**, or **Save** for a link.

The app copies the files first, so the other app can be closed and the originals changed or deleted. They need as much free space on the phone until they are sent.

A notice shows the progress. If the computer is off or the phone isn't at home, the files wait and go on by themselves, also after the app was closed or the phone was restarted. Android decides when an app may work in the background, which can take some minutes, longer while battery saver is on. Opening the app goes on at once.

A shared link needs a connection to the library's computer, which then saves it: a web page as a link, a direct address as a file and a video or gallery with a [downloader plugin](../customize/plugins.md) that is on there. While the computer can't be reached, Curio keeps the link and asks again.

## Plugins

Libraries of a computer or server bring [their own plugins](sharing.md#plugins-on-a-device). Those on the phone use the ones added in the app:

1. Download a plugin as a ZIP file. For the [official plugins](https://github.com/Erehr/curio-plugins) choose **Code › Download ZIP** on their page, which has all of them.
2. Open a library on the phone and tap **Add from ZIP file** in **Settings › Plugins**.
3. If the file has several plugins, choose which ones to add.

- An added plugin is on in every library on the phone. Each library can switch it off and change its permissions there.
- Windows and views open from **Main menu › Plugins**, and for selected assets from **Plugins** in their menu.
- To update a plugin, add its newer ZIP file. Its settings, data and permissions stay.
- Plugins read files and make thumbnails while Curio is on the screen. What is left goes on when it is opened again.
- Plugins that run programs don't load, such as Downloader with yt-dlp and gallery-dl: Android lets apps add no programs. Save such links to a library of a computer or [server](server.md#programs-for-plugins) that has the plugin.
- Uninstalling the app removes them.

## Open in other apps

- **Open with default app** in the menu of an asset opens its file in the app Android has for that type. Without a default, Android asks which one to use. The other app can read the file but not change it. Files of a computer's library are downloaded first.
- **Show in file manager** in the menu of an asset, a location or a folder in it opens the folder in the phone's file manager. It is only there for libraries on the phone.

## Share with other apps

**Share** opens Android's list of apps. It is in the toolbar of an open asset, in the bar for selected assets and in the asset menu. The other app gets the original files, or the address of a web link. Files of a computer's library are downloaded first.

## Save from a browser on the phone

Browsers that take extensions on Android, such as Quetta, can use [Send to Curio](../import/browser.md).

1. In Curio turn on **Settings › API › Enable API** and allow notifications.
2. Install the extension in the browser, open its options and choose **Connect**.
3. Tap the notification with the extension's code. Curio asks whether it may connect.

Curio then keeps running behind other apps, for which Android shows a notification. If Android still ends it, open Curio again. Some phones have a battery setting that lets an app run without limits.

It saves to the libraries on the phone and to the network libraries in the app's list, also when the phone has none of its own. While the computer of one is away, saves wait in the browser. The API is the [same as on a computer](../../api/connect/http.md#other-devices), for other programs on the phone too.

## In the background

Android stops an app soon after it leaves the screen. What Curio was doing then stops after the file it is at and goes on where it was when the app is opened again. With **Settings › API › Enable API** on, Curio keeps running and does more:

| | After leaving the app | With the API on |
|---|---|---|
| Files shared from other apps | Added or sent, also after the app was closed | The same |
| Imports into libraries on the phone, downloads, scans, thumbnails, Auto-Import, and copies or moves started by hand | Go on when the app is opened | Go on |
| Auto-Transfer, offline copies and sending changes made offline | Go on when the app is opened | Go on until they are done |

With the API on, new photos in a library on the phone are also sent at once. What is new on a computer is only looked for while the app is open. If a computer can't be reached, Curio tries again when the phone joins another network or the app is opened.

## Notifications

While Curio isn't on the screen, Android shows what was added or couldn't be: files sent from other apps, assets saved by the browser extension and Auto-Import. Tap a notification to see the assets. **Settings › Notifications › Import notifications** turns them off or limits them to failures. The settings Android has for the app also have the sound and how each kind is shown.

## Limits

- Settings of a computer's library, its locations and backups are changed on the computer.
- A library on the phone can't be shared with other devices. [Copy or move](#copy-and-move-to-another-library) its assets to a computer's library instead.
- Export, **Replace file**, importing from Eagle, MCP, following a theme file, [plugins](#plugins) that run programs and separate windows are only in Curio on a computer. Downloads save web pages as links and direct files as files, unless a plugin handles the site.
- The layout of a phone's screen can't be edited, while a tablet's can.
- A computer's library that isn't [kept on the phone](#use-a-library-offline) can't be opened without a connection to it.
- Videos in formats the phone can't play aren't converted, as they are on a computer.
- **Download** saves originals in the phone's **Downloads** folder.
- **Import files** in the app takes files, not whole folders, and sends them only while the app is open. What is shared from another app goes on without it.
