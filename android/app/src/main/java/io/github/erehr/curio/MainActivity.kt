package io.github.erehr.curio

import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.os.Process
import android.view.View
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** The one window. Its page stays clear of the system's bars, the notch and the keyboard. */
class MainActivity : TauriActivity() {
    private var fullscreen = false
    private val around: View get() = findViewById(android.R.id.content)
    private val bars get() = WindowCompat.getInsetsController(window, window.decorView)
    private val kept get() = getSharedPreferences("phone", Context.MODE_PRIVATE)
    override val handleBackNavigation = false

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        // before the page begins, which asks
        if (savedInstanceState != null) Native.back()
        super.onCreate(savedInstanceState)
        window.isNavigationBarContrastEnforced = false
        // the page takes a moment to say what it looks like, so it begins as it was
        paint(kept.getString(COLOR, null) ?: "#141518", kept.getBoolean(DARK, true))
        ViewCompat.setOnApplyWindowInsetsListener(around) { view, insets ->
            val taken = if (fullscreen) WindowInsetsCompat.Type.ime() else WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
            insets.getInsets(taken).let { view.setPadding(it.left, it.top, it.right, it.bottom) }
            WindowInsetsCompat.CONSUMED
        }
        // an activity made anew, or brought back from the list of recent apps, has its old intent again
        if (savedInstanceState == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) receive(intent)
    }

    /** White until its page is drawn, if it weren't seen through. */
    override fun onWebViewCreate(webView: WebView) = webView.setBackgroundColor(Color.TRANSPARENT)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        receive(intent)
    }

    private fun receive(intent: Intent) {
        Shares.receive(this, intent)
        Notices.tapped(intent)
    }

    override fun onStart() {
        super.onStart()
        Storage.shown = true
        Native.shown(true)
        KeepService.follow(this)
    }

    override fun onStop() {
        super.onStop()
        Storage.shown = false
        Native.shown(false)
    }

    /** The engine's window can't begin twice in one process, so Tauri ends the process with it, which can crash in the graphics that are still at work. Ended here it doesn't, and Android begins `KeepService` again. */
    override fun onDestroy() {
        Process.killProcess(Process.myPid())
        super.onDestroy()
    }

    override fun onResume() {
        super.onResume()
        // they may have been changed in Android's settings
        LocalNetwork.tell(this)
        Storage.tell(this)
        Storage.lookAgain(applicationContext)
    }

    /** The page knows its steps back (`backButton.js`). The web view itself passes over those made without a touch, such as a dialog that opened by itself. */
    fun goBack(page: WebView) = page.evaluateJavascript("history.state?.depth > 0 && (history.back(), true)") { if (it != "true") moveTaskToBack(true) }

    /** The colour behind the system's bars, and whether what is written on them has to be light. */
    fun look(color: String, dark: Boolean) {
        paint(color, dark)
        kept.edit().putString(COLOR, color).putBoolean(DARK, dark).apply()
    }

    private fun paint(color: String, dark: Boolean) {
        val ground = Color.parseColor(color)
        window.decorView.setBackgroundColor(ground)
        around.setBackgroundColor(ground)
        bars.isAppearanceLightStatusBars = !dark
        bars.isAppearanceLightNavigationBars = !dark
    }

    fun fullscreen(on: Boolean) {
        fullscreen = on
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (on) bars.hide(WindowInsetsCompat.Type.systemBars()) else bars.show(WindowInsetsCompat.Type.systemBars())
        ViewCompat.requestApplyInsets(around)
    }

    private companion object {
        const val COLOR = "color"
        const val DARK = "dark"
    }
}
