// Shenzhen Friends for an Android app, as one library module (docs/ANDROID-PLUGIN.md): the core (.so), the Kotlin
// half and its manifest, the facade, the panel's page and the Compose entry points. tools/vendor.sh copies this module
// into an app (src/main/…) with this file; the app adds `implementation(project(":friends-core"))` and needs the
// Android, Kotlin and Compose compiler Gradle plugins on its build's classpath (as any Compose app has them).
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    // FriendsPlugin.kt is in this package and uses its R (the notification icon, the share paths).
    namespace = "com.shenzhen.friends"
    compileSdk = 36
    defaultConfig {
        minSdk = 29
        consumerProguardFiles("consumer-rules.pro")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
}

kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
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
