package io.github.erehr.curio

import android.annotation.SuppressLint
import android.app.Activity
import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat

/** Android's notifications: what Curio did, or asks, while it isn't on show, in the words of the engine (`app/src/android/notices.rs`), and the one Android wants to see for as long as the app is kept running. */
object Notices {
    const val PERMISSION = "android.permission.POST_NOTIFICATIONS"
    const val RUNNING = 1
    private const val TAPPED = "notice"
    private const val ASKED = "noticesAsked"

    private lateinit var app: Context
    private val manager get() = NotificationManagerCompat.from(app)

    fun begin(context: Context) {
        app = context
        manager.createNotificationChannelsCompat(
            listOf(
                channel("added", R.string.channel_added, NotificationManagerCompat.IMPORTANCE_LOW),
                channel("questions", R.string.channel_questions, NotificationManagerCompat.IMPORTANCE_HIGH),
                channel("running", R.string.channel_running, NotificationManagerCompat.IMPORTANCE_LOW),
            ),
        )
    }

    private fun channel(id: String, name: Int, importance: Int) = NotificationChannelCompat.Builder(id, importance).setName(app.getString(name)).setShowBadge(id != "running").build()

    private fun built(channel: String, id: Int, title: String, text: String): NotificationCompat.Builder {
        val open = Intent(app, MainActivity::class.java).setAction(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).putExtra(TAPPED, id)
        return NotificationCompat.Builder(app, channel)
            .setSmallIcon(R.drawable.notice)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setContentIntent(PendingIntent.getActivity(app, id, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
    }

    /** Without the permission Android shows nothing. */
    @SuppressLint("MissingPermission")
    @JvmStatic
    fun show(channel: String, id: Int, title: String, text: String) = manager.notify(id, built(channel, id, title, text).setAutoCancel(true).build())

    @JvmStatic
    fun drop(id: Int) = manager.cancel(id)

    fun running(): Notification =
        built("running", RUNNING, app.getString(R.string.running), app.getString(R.string.running_text)).setOngoing(true).setSilent(true).setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE).build()

    /** Tells the engine when a tap on a notification brought the app here. */
    fun tapped(intent: Intent) {
        val id = intent.getIntExtra(TAPPED, 0)
        if (id > RUNNING) Native.tapped(id)
    }

    /** Asks whether the app may show notifications, the first time there is a reason to, and answers once the person has. */
    fun ask(activity: MainActivity, answered: () -> Unit) {
        val kept = activity.getSharedPreferences("phone", Activity.MODE_PRIVATE)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || manager.areNotificationsEnabled() || kept.getBoolean(ASKED, false)) return answered()
        activity.requestPermissions(arrayOf(PERMISSION)) {
            kept.edit().putBoolean(ASKED, true).apply()
            answered()
        }
    }
}
