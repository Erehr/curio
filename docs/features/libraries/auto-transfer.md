# Auto-Transfer

**Auto-Transfer** (**Settings › Auto-Transfer**) copies or moves new assets from one library to another by itself. Photos taken on the phone arrive in the library on your computer, or what you tag in one library goes to a second.

It sends each asset once. It isn't a sync: what you change or delete later in one library stays as it is in the other.

## Set one up

1. Open **Settings › Auto-Transfer** and choose **Add**. Or right-click a folder, location or smart folder in the sidebar and choose **Set up Auto-Transfer**.
2. Under **From** choose the library and what goes: **All assets**, a location, a folder with its subfolders, or a smart folder.
3. Under **To** choose the library, and a folder of it if they should go into one.
4. Choose the rest and save:

| Setting | Meaning |
|---|---|
| **Copy** or **Move** | A move takes an asset out of the first library once the other one has all of it, [as a move by hand does](transfers.md#between-libraries). |
| **Tags to add there** | Every asset that arrives gets these tags besides its own. |
| **Keep folders** | Assets go into folders of the same names there, below the folder you chose. Missing ones are created. |
| **Include existing assets** | When off, only assets added from then on go. |

Either library can be on this device or be a [network library](sharing.md#open-a-library-of-another-computer). An Auto-Transfer belongs to the device you set it up on, and only that device runs it.

Assets go with their tags, folders, ratings, notes and fields, [as with a transfer by hand](transfers.md#preserved-metadata).

### Photos from the phone

1. In the app for Android [add the location Camera](android.md#photos-where-they-are) to a library on the phone, and [add the computer](android.md#add-a-computer).
2. Choose **Add** in **Settings › Auto-Transfer**. The camera's photos and the computer's library are filled in.
3. Save.

New photos go while the app is open, and the rest when you open it again. Nothing is sent in the background. Mobile data isn't used unless you turn on **Settings › Sharing › Use mobile data for copies and Auto-Transfer**.

## When it runs

- When something changes in the library the assets come from, and once when Curio starts. Curio waits until no more assets arrive for a few seconds, so an import goes as one transfer.
- A network library as the source is asked when Curio starts, every 20 seconds while you have it open and otherwise every 30 minutes.
- **Run now** doesn't wait for any of this.

Curio has to be running on this device. The other computer has to be reachable, with sharing on. If it is off, new assets wait and go once it is back.

A smart folder sends an asset as soon as it matches, also when it was in the library long before. Turned off, an Auto-Transfer catches up when you turn it on again.

## What never goes

- An asset that went before, even when it was renamed, edited or deleted in the other library since.
- An asset you deleted before it went.
- An asset that an Auto-Transfer brought from the library it would go to. So two libraries can send each other what is new, and nothing comes back.

## Assets that wait for you

Each entry shows when assets last went, how many wait and why. Some need a decision, as with a transfer by hand:

- A move would lose values, because the other library has no matching field.
- The other library has the same file with different details.
- The asset changed while it was being transferred, or couldn't be transferred.

**Try again** or **Move without values** has them go, and **Don't transfer** leaves them where they are for good. Other assets go on meanwhile.

When a folder, location or smart folder of an entry is deleted, the entry stops and says so until you choose another. Renaming one changes nothing.

## Related

- [Transfer assets between libraries](transfers.md#between-libraries): Copying and moving by hand, and what travels along.
- [Auto-Import](../import/auto.md): Bringing files from folders into a library.
- [Android app](android.md): Libraries and photos on the phone.
