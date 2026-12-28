package io.github.erehr.curio

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ComponentName
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.TransactionTooLargeException
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.Settings
import android.webkit.MimeTypeMap
import android.webkit.WebView
import androidx.activity.addCallback
import androidx.activity.result.ActivityResult
import androidx.annotation.RequiresApi
import androidx.core.content.FileProvider
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import kotlin.concurrent.thread

@InvokeArg
class LookArgs {
    lateinit var color: String
    var dark = true
}

@InvokeArg
class FullscreenArgs {
    var on = false
}

@InvokeArg
class AskArgs {
    var ask = false
}

@InvokeArg
class StorageArgs {
    /** `pictures` or `all` to put the question to the person, null to only look. */
    var ask: String? = null
}

@InvokeArg
class OpenArgs {
    lateinit var url: String
}

@InvokeArg
class PathArgs {
    lateinit var path: String
}

@InvokeArg
class ShareArgs {
    var paths: Array<String> = arrayOf()

    /** A web address, shared when there are no files. */
    var text: String? = null
}

/** What the page and the engine have Android do (`app/src/android/phone.rs`). */
@TauriPlugin
class PhonePlugin(private val activity: Activity) : Plugin(activity) {
    private val main get() = activity as MainActivity

    /** Added after Tauri's own answer to Back, so it is asked first. */
    override fun load(webView: WebView) {
        main.onBackPressedDispatcher.addCallback(main) { main.goBack(webView) }
    }

    /** Does `work` where windows are changed, and answers once it is done. */
    private fun Invoke.shown(work: () -> Unit) = activity.runOnUiThread {
        try {
            work()
            resolve()
        } catch (e: Exception) {
            reject(e.message ?: e.toString())
        }
    }

    @Command
    fun look(invoke: Invoke) {
        val args = invoke.parseArgs(LookArgs::class.java)
        invoke.shown { main.look(args.color, args.dark) }
    }

    @Command
    fun fullscreen(invoke: Invoke) {
        val args = invoke.parseArgs(FullscreenArgs::class.java)
        invoke.shown { main.fullscreen(args.on) }
    }

    /** The API was turned on or off (`app/src/android/api.rs`). */
    @Command
    fun keep(invoke: Invoke) = activity.runOnUiThread {
        val follow = {
            KeepService.follow(activity)
            invoke.resolve()
        }
        if (Native.keeps()) Notices.ask(main, follow) else follow()
    }

    /** Something begins that may end while the app isn't on show. */
    @Command
    fun notices(invoke: Invoke) = activity.runOnUiThread { Notices.ask(main) { invoke.resolve() } }

    @Command
    fun localNetwork(invoke: Invoke) {
        val args = invoke.parseArgs(AskArgs::class.java)
        val answer = { invoke.resolve(JSObject().put("state", LocalNetwork.state(activity))) }
        if (!args.ask || LocalNetwork.allowed(activity)) return answer()
        activity.runOnUiThread {
            main.requestPermissions(arrayOf(LocalNetwork.PERMISSION)) {
                LocalNetwork.asked(activity)
                LocalNetwork.tell(activity)
                answer()
            }
        }
    }

    @Command
    fun storage(invoke: Invoke) {
        val ask = invoke.parseArgs(StorageArgs::class.java).ask ?: return storageAnswer(invoke)
        activity.runOnUiThread {
            if (ask == "all" && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) startActivityForResult(invoke, allFiles(), "allFilesAnswered")
            else main.requestPermissions(Storage.asked) { storageAnswer(invoke) }
        }
    }

    /** The page of Android's settings that has the question; phones without the app's own have the list of all apps. */
    @RequiresApi(Build.VERSION_CODES.R)
    private fun allFiles(): Intent {
        val own = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.fromParts("package", activity.packageName, null))
        return if (own.resolveActivity(activity.packageManager) != null) own else Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)
    }

    @ActivityCallback
    fun allFilesAnswered(invoke: Invoke, @Suppress("UNUSED_PARAMETER") result: ActivityResult) = storageAnswer(invoke)

    /** The engine knows it before the page does. */
    private fun storageAnswer(invoke: Invoke) {
        Storage.tell(activity)
        invoke.resolve(JSObject().put("access", Storage.access(activity)))
    }

    @Command
    fun folders(invoke: Invoke) {
        thread {
            try {
                val list = JSArray()
                for ((path, count) in Storage.folders(activity)) list.put(JSObject().put("path", path).put("count", count))
                invoke.resolve(JSObject().put("folders", list))
            } catch (e: Exception) {
                invoke.reject(e.message ?: e.toString())
            }
        }
    }

    @Command
    fun pickFolder(invoke: Invoke) = activity.runOnUiThread {
        try {
            startActivityForResult(invoke, Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), "folderPicked")
        } catch (e: ActivityNotFoundException) {
            invoke.reject("This phone has no app to choose a folder with")
        }
    }

    @ActivityCallback
    fun folderPicked(invoke: Invoke, result: ActivityResult) {
        val picked = result.data?.data ?: return invoke.resolve(JSObject())
        val path = Storage.path(activity, picked) ?: return invoke.reject("Only a folder on the phone or its memory card can be chosen")
        invoke.resolve(JSObject().put("path", path))
    }

    /** A ZIP file the person picks, copied to where the engine can read it. */
    @Command
    fun pickZip(invoke: Invoke) = activity.runOnUiThread {
        // some apps have no name of their own for the kind
        val zip = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/zip", "application/x-zip-compressed", "application/octet-stream"))
        // where browsers put what they download
        Storage.document(activity, Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS))?.let { zip.putExtra(DocumentsContract.EXTRA_INITIAL_URI, it) }
        try {
            startActivityForResult(invoke, zip, "zipPicked")
        } catch (e: ActivityNotFoundException) {
            invoke.reject("This phone has no app to choose a file with")
        }
    }

    @ActivityCallback
    fun zipPicked(invoke: Invoke, result: ActivityResult) {
        val picked = result.data?.data ?: return invoke.resolve(JSObject())
        thread {
            val copy = File.createTempFile("picked", ".zip", activity.cacheDir)
            try {
                activity.contentResolver.openInputStream(picked)!!.use { from -> copy.outputStream().use { from.copyTo(it, 1 shl 20) } }
                invoke.resolve(JSObject().put("path", copy.path))
            } catch (e: Exception) {
                copy.delete()
                invoke.reject(e.message ?: e.toString())
            }
        }
    }

    @Command
    fun settings(invoke: Invoke) = invoke.shown {
        activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null)))
    }

    @Command
    fun open(invoke: Invoke) {
        val args = invoke.parseArgs(OpenArgs::class.java)
        invoke.shown {
            try {
                activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(args.url)))
            } catch (e: ActivityNotFoundException) {
                throw Exception("No app opens ${args.url}")
            }
        }
    }

    /** Opens a file in the app Android has for its kind, which may read no other files. */
    @Command
    fun openFile(invoke: Invoke) {
        val file = File(invoke.parseArgs(PathArgs::class.java).path)
        invoke.shown {
            // for a kind Android has no name for, any app can be chosen
            val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "*/*"
            val view = Intent(Intent.ACTION_VIEW).setDataAndType(shareable(file), type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            try {
                activity.startActivity(view)
            } catch (e: ActivityNotFoundException) {
                throw Exception("No app on this phone opens ${file.name}")
            }
        }
    }

    @Command
    fun showFolder(invoke: Invoke) {
        val folder = File(invoke.parseArgs(PathArgs::class.java).path)
        invoke.shown {
            val place = Storage.document(activity, folder) ?: throw Exception("The file manager can't show ${folder.path}")
            try {
                activity.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(place, DocumentsContract.Document.MIME_TYPE_DIR))
            } catch (e: ActivityNotFoundException) {
                throw Exception("No app on this phone shows folders")
            }
        }
    }

    private fun shareable(file: File): Uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", file)

    /** Opens Android's list of apps that take these files, or the address. */
    @Command
    fun share(invoke: Invoke) {
        val args = invoke.parseArgs(ShareArgs::class.java)
        invoke.shown {
            val files = args.paths.map { shareable(File(it)) }
            val send = Intent(if (files.size > 1) Intent.ACTION_SEND_MULTIPLE else Intent.ACTION_SEND)
            if (files.isEmpty()) {
                send.setType("text/plain").putExtra(Intent.EXTRA_TEXT, args.text)
            } else {
                send.type = sharedType(files)
                if (files.size > 1) send.putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(files)) else send.putExtra(Intent.EXTRA_STREAM, files[0])
                // the list reads its previews from here, and the app chosen may read no other files
                send.clipData = ClipData.newUri(activity.contentResolver, null, files[0]).apply { files.drop(1).forEach { addItem(ClipData.Item(it)) } }
                send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val me = arrayOf(ComponentName(activity, MainActivity::class.java))
            try {
                activity.startActivity(Intent.createChooser(send, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, me))
            } catch (e: RuntimeException) {
                // the list of them has to fit in one message
                throw if (e.cause is TransactionTooLargeException) Exception("Android can't share ${files.size} files at once") else e
            }
        }
    }

    /** What all of them are, or half of it (`image/` and any), so that apps for one kind of file are offered. */
    private fun sharedType(files: List<Uri>): String {
        val types = files.map { activity.contentResolver.getType(it) ?: "application/octet-stream" }.toSet()
        val kinds = types.map { it.substringBefore('/') }.toSet()
        return types.singleOrNull() ?: kinds.singleOrNull()?.let { "$it/*" } ?: "*/*"
    }

    @Command
    fun toDownloads(invoke: Invoke) {
        val from = File(invoke.parseArgs(PathArgs::class.java).path)
        thread {
            val files = activity.contentResolver
            var made: Uri? = null
            try {
                val about = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, from.name)
                    put(MediaStore.Downloads.MIME_TYPE, MimeTypeMap.getSingleton().getMimeTypeFromExtension(from.extension.lowercase()) ?: "application/octet-stream")
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                made = files.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, about) ?: throw Exception("Android took no file")
                files.openOutputStream(made)!!.use { to -> from.inputStream().use { it.copyTo(to, 1 shl 20) } }
                files.update(made, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
                invoke.resolve()
            } catch (e: Exception) {
                made?.let { files.delete(it, null, null) }
                invoke.reject(e.message ?: e.toString())
            }
        }
    }

    @Command
    fun sendLater(invoke: Invoke) {
        SendWorker.plan(activity)
        invoke.resolve()
    }
}
