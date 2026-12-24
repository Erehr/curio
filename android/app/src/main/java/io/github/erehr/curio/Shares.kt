package io.github.erehr.curio

import android.app.Activity
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.content.IntentCompat
import java.io.File
import java.io.FileOutputStream
import java.util.UUID
import java.util.concurrent.Executors
import org.json.JSONArray
import org.json.JSONObject

/** Takes what other apps share, and a computer's sign-in link opened from its page in a browser. The files are copied into the app's own storage at once, since the right to read them ends with the window; the engine goes on from there (`app/src/core/remote/sending.rs`). */
object Shares {
    /** Before the address, which alone would open the browser. */
    private const val LINK = "curio:"

    /** With which a browser's extension begins the app, and nothing more. */
    private const val BEGIN = "//open"

    /** One at a time, so a second share doesn't slow the first one down. */
    private val copying = Executors.newSingleThreadExecutor()

    fun receive(activity: Activity, intent: Intent) {
        val streams = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            Intent.ACTION_VIEW -> emptyList()
            else -> return
        }.ifEmpty { intent.clipData?.let(::streamsOf).orEmpty() }
            // an app that names one of Curio's own files would get it back out of the library
            .filter { it.scheme == "content" && it.authority?.startsWith(activity.packageName) != true }
        val text = (if (intent.action == Intent.ACTION_VIEW) intent.dataString?.removePrefix(LINK) else intent.getStringExtra(Intent.EXTRA_TEXT))?.trim().orEmpty()
        if (streams.isEmpty() && (text.isEmpty() || intent.action == Intent.ACTION_VIEW && text.startsWith(BEGIN))) return
        val context = activity.applicationContext
        copying.execute {
            try {
                keep(context, streams, text)
            } catch (e: Exception) {
                Log.w("Curio", "a share couldn't be kept", e)
                activity.runOnUiThread { Toast.makeText(context, R.string.share_failed, Toast.LENGTH_LONG).show() }
            }
        }
    }

    private fun streamsOf(clip: ClipData) = (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri }

    private fun keep(context: Context, streams: List<Uri>, text: String) {
        val id = UUID.randomUUID().toString()
        val folder = File(context.filesDir, "shared/$id")
        check(folder.mkdirs()) { "no folder at $folder" }
        try {
            val files = JSONArray()
            streams.forEachIndexed { n, uri ->
                val to = File(folder, "$n")
                val size = FileOutputStream(to).use { out ->
                    val copied = (context.contentResolver.openInputStream(uri) ?: throw Exception("$uri can't be read")).use { it.copyTo(out, 1 shl 20) }
                    out.fd.sync()
                    copied
                }
                files.put(about(context, uri, n).put("size", size))
            }
            val share = JSONObject().put("files", files).put("at", System.currentTimeMillis())
            if (streams.isEmpty()) share.put("text", text)
            // its presence says that everything else is there
            val part = File(folder, "share.json.part")
            FileOutputStream(part).use { out ->
                out.write(share.toString().toByteArray())
                out.fd.sync()
            }
            check(part.renameTo(File(folder, "share.json"))) { "$part couldn't be renamed" }
        } catch (e: Exception) {
            folder.deleteRecursively()
            throw e
        }
        Native.given(id)
    }

    /** The name and date of a file as its app gives them, with an ending where the name has none. */
    private fun about(context: Context, uri: Uri, n: Int): JSONObject {
        val said = JSONObject()
        var name = ""
        try {
            context.contentResolver.query(uri, null, null, null, null)?.use { row ->
                if (!row.moveToFirst()) return@use
                fun column(of: String) = row.getColumnIndex(of).takeIf { it >= 0 && !row.isNull(it) }
                column(OpenableColumns.DISPLAY_NAME)?.let { name = row.getString(it) }
                val modified = column(DocumentsContract.Document.COLUMN_LAST_MODIFIED)?.let(row::getLong) ?: column(MediaStore.MediaColumns.DATE_MODIFIED)?.let { row.getLong(it) * 1000 }
                if (modified != null && modified > 0) said.put("modified", modified)
            }
        } catch (e: Exception) {
            // an app may answer for the file and not for what it is called
            Log.w("Curio", "nothing is known of $uri", e)
        }
        if (name.isBlank()) name = uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "${n + 1}"
        if (!name.contains('.')) MimeTypeMap.getSingleton().getExtensionFromMimeType(context.contentResolver.getType(uri))?.let { name += ".$it" }
        return said.put("name", name)
    }
}
