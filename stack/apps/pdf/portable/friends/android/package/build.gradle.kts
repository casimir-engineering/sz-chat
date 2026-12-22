// Friends' Android library as one AAR for apps from other developers (ADR 0031): the Kotlin half, the facade, the
// Compose entry points, the core (.so per ABI) and the panel's page. Run by ../tools/package.sh, which builds the
// .so and the panel, writes the manifest without the home-only parts, and passes:
//   -PfriendsVersion=<helper build number>   the version published (e.g. 26120913)
//   -PfriendsStage=<folder>                  AndroidManifest.xml, assets/ and jniLibs/ made by package.sh
//   -PfriendsRepo=<folder>                   the Maven repository written by publishAllPublicationsToFriendsRepository
// Apps of ADR 0030 keep vendoring the module with tools/vendor.sh; nothing here changes them.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library") version "8.13.0"
    id("org.jetbrains.kotlin.android") version "2.2.20"
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.20"
    `maven-publish`
}

val friends = file("../..")
val stage = file(providers.gradleProperty("friendsStage").orNull ?: "build/stage")
val friendsVersion = providers.gradleProperty("friendsVersion").orNull ?: "0-SNAPSHOT"
val friendsRepo = file(providers.gradleProperty("friendsRepo").orNull ?: "build/maven")

group = "engineering.casimir"
version = friendsVersion

android {
    // FriendsPlugin.kt is in this package and uses its R (the notification icon, the share paths).
    namespace = "com.shenzhen.friends"
    compileSdk = 36
    defaultConfig {
        minSdk = 29
        consumerProguardFiles(
            "$friends/tauri/android/consumer-rules.pro",
            "$friends/android/consumer-rules.pro",
            "$friends/android/plugin/consumer-rules.pro",
        )
    }
    sourceSets {
        getByName("main") {
            manifest.srcFile(File(stage, "AndroidManifest.xml"))
            java.srcDirs(
                "$friends/tauri/android/src/main/java",
                "$friends/android/shim",
                "$friends/android/embed",
                "$friends/android/plugin/src",
            )
            res.srcDirs("$friends/tauri/android/src/main/res")
            assets.srcDirs(File(stage, "assets"))
            jniLibs.srcDirs(File(stage, "jniLibs"))
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
    publishing {
        singleVariant("release") { withSourcesJar() }
    }
}

kotlin { compilerOptions { jvmTarget.set(JvmTarget.JVM_17) } }

dependencies {
    testImplementation("junit:junit:4.13.2")
    // What the Compose entry points take and give (FriendsTheme.fromMaterial, StateFlow): the app has these already.
    api(platform("androidx.compose:compose-bom:2025.10.01"))
    api("androidx.compose.ui:ui")
    api("androidx.compose.material3:material3")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.core:core-ktx:1.17.0")
    // No androidx.appcompat: android/shim names AppCompatActivity ComponentActivity (a type alias).
    implementation("androidx.activity:activity-compose:1.11.0")
    // Friends' animal avatars are SVGs.
    implementation("io.coil-kt.coil3:coil-compose:3.3.0")
    implementation("io.coil-kt.coil3:coil-svg:3.3.0")
}

publishing {
    publications {
        register<MavenPublication>("release") {
            groupId = "engineering.casimir"
            artifactId = "shenzhen-friends"
            version = friendsVersion
            afterEvaluate { from(components["release"]) }
            pom {
                name.set("Shenzhen Friends for Android")
                description.set(
                    "Chat, file sending and shared folders between people, as a Compose panel for your Android app.",
                )
                url.set("https://github.com/casimir-engineering/shenzhen-friends")
                licenses {
                    license {
                        name.set("Apache License, Version 2.0")
                        url.set("https://www.apache.org/licenses/LICENSE-2.0")
                    }
                }
                scm {
                    url.set("https://github.com/casimir-engineering/shenzhen-friends")
                    connection.set("scm:git:https://github.com/casimir-engineering/shenzhen-friends.git")
                }
                developers {
                    developer {
                        id.set("shenzhen-friends")
                        name.set("The Shenzhen Friends authors")
                        url.set("https://github.com/casimir-engineering/shenzhen-friends")
                    }
                }
            }
        }
    }
    repositories {
        maven {
            name = "friends"
            url = uri(friendsRepo)
        }
    }
}
