package io.github.erehr.curio

import android.app.ActivityManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.RemoteException
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

/** The way to `DecoderService` for the engine (`src/android/decoders.rs`). Its process is there while it is asked, and a little longer. */
object Decoders {
    const val ASK = IBinder.FIRST_CALL_TRANSACTION
    private const val STAYS_MS = 20_000L
    private const val STARTS_S = 10L

    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())
    private val unasked = Runnable { synchronized(this) { if (asking == 0) reached?.let { leave(it) } } }
    private var asking = 0
    private var reached: Reached? = null

    /** One connection. The process may end at any moment, and the next question begins it anew. */
    private class Reached : ServiceConnection {
        val service = CompletableFuture<IBinder>()

        override fun onServiceConnected(name: ComponentName, there: IBinder) {
            service.complete(there)
        }

        override fun onServiceDisconnected(name: ComponentName) = leave(this)
    }

    fun begin(context: Context) {
        app = context
    }

    /** Has `what` answered into the pipe `to`, which is closed here. */
    @JvmStatic
    fun ask(what: String, to: Int): Boolean = ParcelFileDescriptor.adoptFd(to).use { pipe ->
        synchronized(this) { asking++ }
        main.removeCallbacks(unasked)
        // the process may have ended since the question before
        tell(what, pipe) || tell(what, pipe)
    }

    /** One that was asked for is answered. */
    @JvmStatic
    fun done() {
        val last = synchronized(this) { --asking == 0 }
        if (last) main.postDelayed(unasked, STAYS_MS)
    }

    /** Ends a process that hangs, from here, as it may not hear any more. */
    @JvmStatic
    fun end() = app.getSystemService(ActivityManager::class.java).runningAppProcesses.orEmpty().filter { it.processName.endsWith(":decoders") }.forEach { Process.killProcess(it.pid) }

    private fun tell(what: String, pipe: ParcelFileDescriptor): Boolean {
        val way = reach()
        val data = Parcel.obtain()
        return try {
            data.writeString(what)
            data.writeFileDescriptor(pipe.fileDescriptor)
            way.service.get(STARTS_S, TimeUnit.SECONDS).transact(ASK, data, null, IBinder.FLAG_ONEWAY)
        } catch (e: RemoteException) {
            false
        } catch (e: TimeoutException) {
            false
        } finally {
            data.recycle()
        }.also { if (!it) leave(way) }
    }

    @Synchronized
    private fun reach(): Reached = reached ?: Reached().also {
        reached = it
        app.bindService(Intent(app, DecoderService::class.java), Context.BIND_AUTO_CREATE, Runnable::run, it)
    }

    @Synchronized
    private fun leave(way: Reached) {
        if (reached !== way) return
        reached = null
        app.unbindService(way)
    }
}
