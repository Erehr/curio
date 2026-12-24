package app.tauri

/** Tauri's Kotlin is compiled with the app's and expects what a module of its own would have. */
internal object BuildConfig {
    val DEBUG = io.github.erehr.curio.BuildConfig.DEBUG
}
