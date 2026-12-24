import java.util.Properties
import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
}

/** The oldest Android the app runs on, which the native library is linked for. */
val oldest = 29
val rustTargets = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")
/** `-Pabi=x86_64` builds for the emulator; phones are arm64. */
val abis = providers.gradleProperty("abi").getOrElse("arm64-v8a").split(",")
val ndk = file(System.getenv("ANDROID_NDK_HOME") ?: error("ANDROID_NDK_HOME names the folder of the Android NDK"))
val tauriDir: String by extra
val cargoTarget: String by extra
val curioVersion = Regex("\"version\": *\"([^\"]+)\"").find(rootDir.parentFile.resolve("tauri.conf.json").readText())!!.groupValues[1]

/** Builds the engine and the shell in `app/src/android/` as the library the app loads; Tauri's build scripts write their part of the Kotlin meanwhile. */
abstract class CargoBuild @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val targets: MapProperty<String, String>
    @get:Input abstract val release: Property<Boolean>
    @get:Input abstract val api: Property<Int>
    @get:Internal abstract val crate: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Internal abstract val built: DirectoryProperty
    @get:OutputDirectory abstract val kotlin: DirectoryProperty
    @get:OutputDirectory abstract val libraries: DirectoryProperty

    @TaskAction
    fun build() {
        val host = ndk.get().asFile.resolve("toolchains/llvm/prebuilt").listFiles()!!.single().resolve("bin")
        val exe = if (System.getProperty("os.name").startsWith("Windows")) ".exe" else ""
        val profile = if (release.get()) "release" else "debug"
        for ((abi, target) in targets.get()) {
            val clang = host.resolve("clang$exe").path
            val aim = "--target=$target${api.get()}"
            val lower = target.replace('-', '_')
            val upper = lower.uppercase()
            exec.exec {
                workingDir = crate.get().asFile
                environment(
                    mapOf(
                        "CARGO_TARGET_${upper}_LINKER" to clang,
                        "CARGO_TARGET_${upper}_RUSTFLAGS" to "-Clink-arg=$aim",
                        "CC_$lower" to clang,
                        "CXX_$lower" to host.resolve("clang++$exe").path,
                        "CFLAGS_$lower" to aim,
                        "CXXFLAGS_$lower" to aim,
                        "AR_$lower" to host.resolve("llvm-ar$exe").path,
                        "WRY_ANDROID_PACKAGE" to "io.github.erehr.curio",
                        "WRY_ANDROID_LIBRARY" to "curio",
                        "WRY_ANDROID_KOTLIN_FILES_OUT_DIR" to kotlin.get().asFile.path,
                        "CARGO_PROFILE_RELEASE_STRIP" to "symbols",
                    ),
                )
                // the library alone: the other platforms' programs need none, so Cargo.toml doesn't ask for it
                commandLine(listOf("cargo", "rustc", "--locked", "--lib", "--crate-type", "cdylib", "--no-default-features", "--features", "android", "--target", target) + if (release.get()) listOf("--release") else listOf())
            }
            val to = libraries.get().asFile.resolve(abi)
            to.mkdirs()
            built.get().asFile.resolve("$target/$profile/libcurio.so").copyTo(to.resolve("libcurio.so"), overwrite = true)
        }
    }
}

android {
    namespace = "io.github.erehr.curio"
    compileSdk {
        version = release(37) { minorApiLevel = 0 }
    }
    buildToolsVersion = "36.1.0"
    ndkPath = ndk.path

    defaultConfig {
        applicationId = "io.github.erehr.curio"
        minSdk = oldest
        targetSdk = 37
        versionName = curioVersion
        versionCode = curioVersion.split(".").take(3).map { it.takeWhile(Char::isDigit).toInt() }.let { (major, minor, patch) -> major * 1_000_000 + minor * 1_000 + patch }
        ndk { abiFilters += abis }
    }

    // the maintainer's key, which is in no repository; without it a release comes out unsigned
    val keyFile = rootProject.file("keystore.properties")
    val key = Properties().apply { if (keyFile.exists()) keyFile.inputStream().use(::load) }
    if (keyFile.exists()) {
        signingConfigs.create("release") {
            storeFile = rootProject.file(key.getProperty("storeFile"))
            storePassword = key.getProperty("storePassword")
            keyAlias = key.getProperty("keyAlias")
            keyPassword = key.getProperty("keyPassword") ?: key.getProperty("storePassword")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro", File(tauriDir, "consumer-rules.pro"))
            signingConfig = signingConfigs.findByName("release")
        }
    }

    buildFeatures {
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets["main"].kotlin.directories += File(tauriDir, "src/main/java").path
}

androidComponents {
    onVariants { variant ->
        val cargo = tasks.register<CargoBuild>("cargo${variant.name.replaceFirstChar(Char::uppercase)}") {
            targets.set(abis.associateWith { rustTargets.getValue(it) })
            release.set(variant.buildType == "release")
            api.set(oldest)
            crate.set(rootDir.parentFile)
            ndk.set(project.file(System.getenv("ANDROID_NDK_HOME")))
            built.set(File(cargoTarget))
            // Cargo knows what changed
            outputs.upToDateWhen { false }
        }
        variant.sources.kotlin!!.addGeneratedSourceDirectory(cargo, CargoBuild::kotlin)
        variant.sources.jniLibs!!.addGeneratedSourceDirectory(cargo, CargoBuild::libraries)
    }
}

dependencies {
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core-ktx:1.18.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    implementation("androidx.webkit:webkit:1.16.0")
    implementation("androidx.work:work-runtime:2.11.2")
    // what Tauri's Kotlin needs, in the versions it names
    implementation("com.fasterxml.jackson.core:jackson-databind:2.15.3")
    implementation("com.fasterxml.jackson.datatype:jackson-datatype-json-org:2.15.3") {
        exclude(group = "org.json", module = "json")
    }
}
