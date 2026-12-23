# called from Rust by name (wry, tao and Tauri's plugins)
-keep class app.curio.android.** { *; }
-keep class app.tauri.** { *; }
-dontwarn java.beans.**
