package io.github.erehr.curio

import android.app.Application
import android.os.Build
import android.provider.Settings

/** Begins every process of the app, for its window or for work in the background. */
class CurioApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Native.start(filesDir.path, cacheDir.path, Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL)
        LocalNetwork.tell(this)
        Metered.follow(this)
        Storage.tell(this)
        Storage.follow(this)
    }
}
