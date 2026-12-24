package io.github.erehr.curio

import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat

/** Android 17 keeps an app off the local network until the person allows it. */
object LocalNetwork {
    const val PERMISSION = "android.permission.ACCESS_LOCAL_NETWORK"
    private const val ASKED = "localNetworkAsked"

    private fun kept(context: Context) = context.getSharedPreferences("phone", Context.MODE_PRIVATE)

    fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN || ContextCompat.checkSelfPermission(context, PERMISSION) == PackageManager.PERMISSION_GRANTED

    fun tell(context: Context) = Native.localNetwork(allowed(context))

    fun asked(context: Context) = kept(context).edit().putBoolean(ASKED, true).apply()

    /** `allowed`, `ask`, or `refused` once Android no longer puts the question to the person. */
    fun state(activity: Activity): String = when {
        allowed(activity) -> "allowed"
        !kept(activity).getBoolean(ASKED, false) || ActivityCompat.shouldShowRequestPermissionRationale(activity, PERMISSION) -> "ask"
        else -> "refused"
    }
}
