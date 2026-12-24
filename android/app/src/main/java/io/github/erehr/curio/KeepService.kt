package io.github.erehr.curio

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/** Keeps the app's process running while other apps are used, for as long as the API is on (`app/src/android/api.rs`). Android begins it again after ending it. */
class KeepService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, Notices.RUNNING, Notices.running(), type)
        running = true
        // turned off while Android had ended it
        if (!Native.keeps()) stopSelf()
        return START_STICKY
    }

    override fun onDestroy() {
        running = false
        super.onDestroy()
    }

    companion object {
        /** Whether the app works while it isn't on show. */
        @Volatile var running = false
            private set

        /** Begins or ends it, as the engine wants it now. Android lets an app on show begin one. */
        fun follow(context: Context) {
            val service = Intent(context, KeepService::class.java)
            if (!Native.keeps()) {
                context.stopService(service)
                return
            }
            if (running) return
            try {
                ContextCompat.startForegroundService(context, service)
            } catch (e: IllegalStateException) {
                Log.w("Curio", "Android doesn't keep the app running", e)
            }
        }
    }
}
