# Auto-Transfer

**Auto-Transfer** (**Settings › Auto-Transfer**) automatically copies or moves new assets from one library to another, such as photos from phone to computer, or assets with a certain tag to a second library.

Each asset is transferred once. Later edits and deletions aren't synced.

## Set one up

1. Open **Settings › Auto-Transfer** and choose **Add**. Or right-click a folder, location or smart folder in the sidebar and choose **Set up Auto-Transfer**. A new entry is off until it is switched on.
2. Choose the library under **From**, and in **What to transfer** either **All assets**, a location, a folder with its subfolders, or a smart folder.
3. Choose the destination library under **To**, and whether to **Copy** or **Move**. A move removes assets from the source library once their transfer is verified, [as a manual move does](transfers.md#between-libraries).
4. Add options where the defaults don't fit.
5. Switch the entry on.

| Option | Meaning |
|---|---|
| **Destination** | The folder transferred assets are placed in. Without it they are at the library's top level. |
| **Tags** | Adds these tags to every transferred asset, beside its own. |
| **Folder structure** | **Keep and create missing folders** places assets in folders of the same names in the destination. |
| **Existing assets** | **Include** also transfers what is in the source already. Otherwise only assets added after the entry was switched on are transferred. |
| **Schedule** | [When assets are transferred](#schedule-and-delay). |
| **Transfer delay** | [How long an asset stays before its transfer](#schedule-and-delay). |

Changes are saved as they are made. An entry that is on waits 30 seconds after a change before it continues.

Either library can be on this device or be a [network library](sharing.md#open-a-library-of-another-computer). An Auto-Transfer belongs to the device it was set up on, and only that device runs it. A [server](server.md) runs none itself, but its libraries can be the source or the destination.

Tags, folders, ratings, notes and fields are transferred too, [as with a manual transfer](transfers.md#preserved-metadata).

### Photos from the phone

1. In the app for Android [add the location Camera](android.md#photos-where-they-are) to a library on the phone, and [add the computer](android.md#add-a-computer).
2. Choose **Add** in **Settings › Auto-Transfer**. The camera's photos and the computer's library are filled in.
3. Switch the entry on.

<figure class="curio-shot curio-shot--clear" markdown>
![Adding the phone's Camera folder as a location, and an Auto-Transfer that moves its new photos to a library on Studio PC](../../assets/screenshots/auto-transfer.png)
<figcaption>The Camera folder added as a location, and an Auto-Transfer that moves its new photos to a folder on the computer and tags them.</figcaption>
</figure>

New photos are transferred while the app is open, or in the background while [the API keeps it running](android.md#in-the-background). Mobile data isn't used, not even to look for new assets, unless **Settings › Sharing › Use mobile data for offline copies and Auto-Transfer** is on.

## When it runs

- When the source library changes, when Curio starts and, on a phone, whenever the app is opened again. Curio waits a few seconds for more assets, so an import becomes one transfer.
- A network library as the source is checked when Curio starts, every 20 seconds while it is open and otherwise every 30 minutes.
- **Run now** starts it immediately, whatever the schedule and the delay.

Curio must be running on this device, and the other computer must be reachable with sharing on. Otherwise new assets wait until it is.

A smart folder transfers an asset once it matches, even if it was already in the library. When an Auto-Transfer is turned back on, it catches up with the assets added meanwhile.

### Schedule and delay

- **Schedule**:
  - **Live** (default): Transfers new assets as they are added.
  - **Every 5 minutes** to **Every day**: Collects new assets and transfers them together at each interval. One missed while Curio was closed or the other computer was off is made up for as soon as possible.
  - **Manual only**: Transfers only with **Run now**. The entry shows how many assets are waiting.
- **Transfer delay**: Transfers an asset only after it has been in the source library for this long, from 1 minute to 1 day. Assets deleted before then aren't transferred.

## What is skipped

- Assets that were already transferred, even if they were renamed, edited or deleted in the destination since.
- Assets deleted before their transfer.
- Assets that came from the destination through an Auto-Transfer. Two libraries can therefore send each other new assets without duplicates.

## Assets that need a decision

Each entry shows the last transfer, how many assets are waiting and why. Some need a decision, as with a manual transfer:

- A move would lose values, because the other library has no matching field.
- The other library has the same file with different details.
- The asset changed during the transfer, or the transfer failed.

**Try again** or **Move without values** transfers them, and **Skip** excludes them permanently. The answer applies only to the assets in the list. Other assets are transferred meanwhile.

If the folder, location or smart folder of an entry is deleted, the entry stops until another is chosen. Renaming one has no effect on it.

## Related

- [Transfer assets between libraries](transfers.md#between-libraries): Copy and move assets manually, and what is preserved.
- [Auto-Import](../import/auto.md): Import files from watched folders.
- [Android app](android.md): Libraries and photos on a phone.
