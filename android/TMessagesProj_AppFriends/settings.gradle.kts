pluginManagement {
    repositories { google(); mavenCentral(); gradlePluginPortal() }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        exclusiveContent {
            forRepository { maven("https://jitpack.io") }
            filter { includeModule("cz.adaptech.tesseract4android", "tesseract4android") }
        }
    }
}
rootProject.name = "SZMessenger"
include(":friends")
project(":friends").projectDir = file("../../stack/apps/pdf/portable/friends/android/package")
// build.sh writes this copy without the plugin versions, which this project's own build decides.
project(":friends").apply { buildFileName = file("build/stage/friends.gradle.kts").toRelativeString(projectDir) }
