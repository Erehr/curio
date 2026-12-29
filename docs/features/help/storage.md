# Recovery

What to do about moved drives, missing files, interrupted file operations and a damaged database. The tools are in **Settings › Storage**, **Settings › Backup** and the **Missing & offline** sidebar view.

## Missing vs offline

Files on an unplugged drive aren't treated as deleted:

| Status | Meaning | What to do |
|---|---|---|
| **Storage offline** | The drive, mount point or network share for an indexed Location is unreachable. | Reconnect the drive or network share. Curio brings its assets back online automatically without a full rescan. |
| **Missing** | The location is online, but the file is no longer at its recorded path. | Click **Relink** in the Inspector, run **Rescan** (Curio matches moved files by hash or inode) or **Relocate** a moved folder. |

## Relocate

- **Relocate a Location**: Open **Settings › Storage** and click **Relocate** beside the Location (or right-click it in the sidebar and choose **Relocate**). Pick the new folder to update every asset path while keeping all tags, folders, ratings, notes and custom fields.
- **Relink one missing file**: Select the missing asset, open **File & location** in the Inspector and click **Relink** (or right-click the asset and choose **More › Locate missing file**). Select the file's new path to relink it without losing metadata.
- **Forget a missing grouped member**: If a grouped companion file (such as an `.xmp` sidecar) was intentionally deleted, click **Forget** next to it in the Inspector's **Files** widget.

## Stray files

An operation cut off by a crash can leave files in `<Library>.curio/files/` that belong to no asset:

1. Open **Settings › Storage** and check the **Files** section.
2. Click **Add back to library** to index those files, or click **Send to Recycle Bin** to remove unwanted stray files.

## Pending ops

Curio finishes file operations that were interrupted, such as by a crash, at the next start. One that still fails, for example because another program has the file open, is listed:

1. Open **Settings › Storage** and check the **Files** section.
2. Close any program holding the file open and click **Retry** (or **Retry all**) to finish the operation.
3. Click **Forget** (or **Forget all**) to clear a stuck entry if the file is gone or no longer needed.

## Database

In **Settings › Backup › Maintenance**:

- **Check integrity**: Runs SQLite's integrity check on `library.db` and reports whether the database structure and indexes are healthy.
- **Optimize**: Compacts unused space and refreshes query planner statistics after large imports or purges.

## Restore

If `library.db` is damaged or a bulk change has to be rolled back:

1. Open **Settings › Backup › Database backups** and click **Restore a backup**.
2. Review the available manual, automatic, pre-migration and before-restore snapshots with their dates, schema versions and sizes.
3. Click **Restore** on a snapshot, or click **Choose file** to pick a backup from another folder.
4. Confirm the restore. Curio saves a safety copy of the current database before swapping in the backup and restarting.
5. Run **Rescan** on the Locations and check **Files** in **Settings › Storage** for any stray files. See [Back up and restore](../libraries/backup.md).
