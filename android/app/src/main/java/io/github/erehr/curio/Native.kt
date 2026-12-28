package io.github.erehr.curio

/** The engine, from `app/src/android/native.rs`. */
object Native {
    init {
        System.loadLibrary("curio")
    }

    @JvmStatic external fun start(files: String, cache: String, name: String, languages: String)

    /** Whether the app is to be kept running while another is used. */
    @JvmStatic external fun keeps(): Boolean

    /** Android ended the app while it was out of sight, and shows it again. */
    @JvmStatic external fun back()

    /** The person tapped the notification with this number. */
    @JvmStatic external fun tapped(id: Int)

    /** Whether Android lets the app on the local network now. */
    @JvmStatic external fun localNetwork(allowed: Boolean)

    /** The phone is on another network. */
    @JvmStatic external fun network()

    /** Whether what is loaded now may cost the person something. */
    @JvmStatic external fun metered(metered: Boolean)

    /** The window is on show, or no longer: out of sight nothing works but `send`. */
    @JvmStatic external fun shown(shown: Boolean)

    /** What the app may do with the shared storage (`Storage.access`), and the folders of it, one a line. */
    @JvmStatic external fun storage(access: String, volumes: String)

    /** Files of the shared storage changed. Returns once the libraries on show have looked. */
    @JvmStatic external fun storageChanged()

    /** What another app gave is whole in the folder `id`. */
    @JvmStatic external fun given(id: String)

    /** Sends what waits, for as long as something moves and `patience` seconds more. Answers whether nothing is left. */
    @JvmStatic external fun send(patience: Int): Boolean

    /** Ends the wait of `send`. */
    @JvmStatic external fun stopWaiting()
}
