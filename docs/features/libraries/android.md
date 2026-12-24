# Android app

Open the libraries of your computers on an Android phone or tablet, and send files to them from other apps. The app keeps no library on the phone. It needs Curio on a computer, or [Server](server.md), with sharing turned on.

It shows the same window as a [browser on a phone](sharing.md#on-a-phone-or-tablet) and does the same with a finger. Unlike a browser it:

- Encrypts the connection at home too, and stays signed in for longer than 30 days.
- Lists the libraries of several computers together.
- Appears where other apps offer **Share**, and goes on sending when it is closed.

The app needs Android 10 or later on an arm64 phone.

## Install

1. Download `Curio-<version>-android-arm64.apk` from [**GitHub Releases**](https://github.com/Erehr/curio/releases) on the phone and open it.
2. Allow the browser or file manager to install apps when Android asks.

To update, open a newer APK. Your computers, settings and files still waiting to be sent stay.

## Add a computer

1. On the computer turn on sharing and choose **Add device** in **Settings › Sharing**. See [Other devices](sharing.md#add-a-device).
2. In the app choose **Add network library**, then **Scan QR code** and point the camera at the code on the computer. Or type the address shown there, compare the fingerprint and type the six-digit code.

You can also open the sign-in link in the phone's browser and choose **Use the Curio app** there, or share the link with Curio from another app. The app then shows the address and waits for you to choose **Connect**.

On Android 17 and later, Android asks whether Curio may find and connect to nearby devices. It means the computers on your network, and without it the app can't reach yours. If you refused, choose **Open Android's settings** in the app and allow **Nearby devices** under **Permissions**.

The app starts with the library you used last. If it can't be opened, choose **Try again** or **Choose another library**.

**Settings › Sharing** in the app lists the computers you added. Remove one there to sign out of it.

## Send files from other apps

1. Choose **Share** in a gallery, browser or file manager, then **Curio**.
2. Choose the library, and a folder if that library is open.
3. Choose **Add**.

The app copies the files first, so the other app can be closed and the originals changed or deleted. They need as much free space on the phone until they are sent.

A notice shows the progress. If the computer is off or the phone isn't at home, the files wait and go on by themselves, also after the app was closed or the phone was restarted. Android decides when an app may work in the background, which can take some minutes, longer while battery saver is on. Opening the app goes on at once.

A shared link is saved as a link in the open library.

## Limits

- Settings of the library, its locations, backups and plugins are changed on the computer.
- Nothing can be browsed without a connection to the computer.
- **Download** saves originals in the phone's **Downloads** folder.
- **Import files** in the app takes files, not whole folders, and sends them only while the app is open. What you share from another app goes on without it.
