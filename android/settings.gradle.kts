import groovy.json.JsonSlurper

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "Curio"
include(":app")

// where Cargo keeps Tauri, whose Kotlin is compiled with this app's, and what it builds
val metadata = providers.exec {
    workingDir = rootDir.parentFile
    commandLine("cargo", "metadata", "--format-version", "1", "--locked", "--no-default-features", "--features", "android", "--filter-platform", "aarch64-linux-android")
}.standardOutput.asText.get()
val cargo = JsonSlurper().parseText(metadata) as Map<*, *>
val tauri = (cargo["packages"] as List<*>).map { it as Map<*, *> }.first { it["name"] == "tauri" }
gradle.beforeProject {
    extra["tauriDir"] = File(tauri["manifest_path"] as String).parentFile.resolve("mobile/android").path
    extra["cargoTarget"] = cargo["target_directory"] as String
}
