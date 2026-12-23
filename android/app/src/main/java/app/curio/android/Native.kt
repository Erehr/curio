package app.curio.android

/** The engine, from `app/src/android/native.rs`. */
object Native {
    init {
        System.loadLibrary("curio")
    }

    @JvmStatic external fun start(files: String, cache: String, name: String)

    /** Whether Android lets the app on the local network now. */
    @JvmStatic external fun localNetwork(allowed: Boolean)

    /** What another app gave is whole in the folder `id`. */
    @JvmStatic external fun given(id: String)

    /** Sends what waits, for as long as something moves and `patience` seconds more. Answers whether nothing is left. */
    @JvmStatic external fun send(patience: Int): Boolean

    /** Ends the wait of `send`. */
    @JvmStatic external fun stopWaiting()
}
