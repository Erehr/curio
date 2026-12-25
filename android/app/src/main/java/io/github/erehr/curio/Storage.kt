package io.github.erehr.curio

import android.Manifest.permission.ACCESS_MEDIA_LOCATION
import android.Manifest.permission.READ_EXTERNAL_STORAGE
import android.Manifest.permission.READ_MEDIA_IMAGES
import android.Manifest.permission.READ_MEDIA_VIDEO
import android.Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED
import android.Manifest.permission.WRITE_EXTERNAL_STORAGE
import android.content.Context
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.HandlerThread
import android.provider.DocumentsContract
import android.provider.MediaStore
import androidx.core.content.ContextCompat
import java.io.File

/** The storage the phone's apps share, where the photos are: what Android lets the app do there, and what changes in it. */
object Storage {
    /** Changes come in numbers, as when photos are copied to the phone, so they are looked at after a pause. */
    private const val PAUSE = 1500L

    /** Android's own names for the folders of the shared storage. */
    private const val DOCUMENTS = "com.android.externalstorage.documents"

    /** What lets the app see everyone's pictures and videos. */
    private val reading = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> arrayOf(READ_MEDIA_IMAGES, READ_MEDIA_VIDEO)
        else -> arrayOf(READ_EXTERNAL_STORAGE)
    }

    /** The same for those the person picks one by one. */
    private val picking = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) reading + READ_MEDIA_VISUAL_USER_SELECTED else reading

    /** What to ask the person for, in one question. Android 10 has the same one for all files. Without the last, Android blanks the place a photo was taken at in what the app reads of the file, and copies would lack it. */
    val asked: Array<String> = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) picking else reading + WRITE_EXTERNAL_STORAGE) + ACCESS_MEDIA_LOCATION

    private val work by lazy { Handler(HandlerThread("storage").apply { start() }.looper) }
    private var seen: String? = null
    private var waiting = false

    /** Whether the window is on show. While it isn't, and nothing keeps the app running, changes are left until `lookAgain`. */
    @Volatile var shown = false

    private fun granted(context: Context, permission: String) = ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

    /** As `Access` in `app/src/core/system/phone.rs` has it. */
    fun access(context: Context): String = when {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) Environment.isExternalStorageManager() else granted(context, WRITE_EXTERNAL_STORAGE) -> "all"
        reading.all { granted(context, it) } -> "pictures"
        picking.any { granted(context, it) } -> "chosen"
        else -> "nothing"
    }

    /** The phone's own storage, then its memory cards. */
    private fun volumes(context: Context): List<String> =
        context.getExternalFilesDirs(null).filterNotNull().filter { Environment.getExternalStorageState(it) == Environment.MEDIA_MOUNTED }.map { it.path.substringBefore("/Android/") }

    fun tell(context: Context) = Native.storage(access(context), volumes(context).joinToString("\n"))

    /** Has the engine hear of what other apps change, through Android's own list of the files there. */
    fun follow(context: Context) {
        context.contentResolver.registerContentObserver(MediaStore.AUTHORITY_URI, true, object : ContentObserver(work) {
            override fun onChange(self: Boolean) {
                if (waiting || !shown && !KeepService.running) return
                waiting = true
                work.postDelayed({
                    waiting = false
                    look(context)
                }, PAUSE)
            }
        })
        work.post { seen = state(context) }
    }

    /** What changed while the app was asleep isn't told, so it looks when it is on show again. */
    fun lookAgain(context: Context) = work.post { look(context) }

    private fun look(context: Context) {
        val now = state(context)
        if (now == seen) return
        seen = now
        Native.storageChanged()
    }

    /** Differs after any change to the files Android knows. Android 10 keeps no count of them. */
    private fun state(context: Context): String =
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) System.nanoTime().toString()
        else MediaStore.getExternalVolumeNames(context).sorted().joinToString { "$it ${MediaStore.getVersion(context, it)} ${MediaStore.getGeneration(context, it)}" }

    /** The folders with pictures or videos the app may see, and how many each has; the one with the newest first. */
    fun folders(context: Context): Map<String, Int> {
        val found = LinkedHashMap<String, Int>()
        val column = MediaStore.Files.FileColumns.DATA
        val kinds = "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN (${MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE}, ${MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO})"
        context.contentResolver.query(MediaStore.Files.getContentUri("external"), arrayOf(column), kinds, null, "${MediaStore.Files.FileColumns.DATE_ADDED} DESC")?.use {
            while (it.moveToNext()) it.getString(0)?.substringBeforeLast('/')?.let { folder -> found[folder] = (found[folder] ?: 0) + 1 }
        }
        // others have more than pictures in them
        if (access(context) == "all") for (name in arrayOf(Environment.DIRECTORY_DOWNLOADS, Environment.DIRECTORY_DOCUMENTS)) {
            val folder = File(Environment.getExternalStorageDirectory(), name)
            if (folder.isDirectory) found.putIfAbsent(folder.path, 0)
        }
        return found
    }

    /** The path of a folder picked in Android's own dialog; null for one of a cloud or another app. */
    fun path(context: Context, picked: Uri): String? {
        if (picked.authority != DOCUMENTS) return null
        val (volume, folder) = (DocumentsContract.getTreeDocumentId(picked) + ":").split(":")
        val root = when (volume) {
            "primary" -> Environment.getExternalStorageDirectory().path
            "home" -> File(Environment.getExternalStorageDirectory(), Environment.DIRECTORY_DOCUMENTS).path
            else -> volumes(context).find { it.endsWith("/$volume") } ?: return null
        }
        return File(root, folder).path
    }

    /** What Android's file manager knows a folder by; null for one outside the shared storage. */
    fun document(context: Context, folder: File): Uri? {
        val volume = volumes(context).find { folder.startsWith(it) } ?: return null
        val name = if (volume == Environment.getExternalStorageDirectory().path) "primary" else volume.substringAfterLast('/')
        return DocumentsContract.buildDocumentUri(DOCUMENTS, "$name:${folder.relativeTo(File(volume)).path}")
    }
}
