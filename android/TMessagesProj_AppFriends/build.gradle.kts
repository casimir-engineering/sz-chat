import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application") version "9.5.3"
    id("com.android.library") version "9.5.3" apply false
    id("org.jetbrains.kotlin.android") version "2.2.20"
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.20"
    id("com.google.devtools.ksp") version "2.2.20-2.0.4"
}

project(":friends").layout.buildDirectory.set(layout.buildDirectory.dir("plugin"))

// The shared Friends bridge logs link, package and account details in other clients.
// Compile a private copy here so Kotlin removes both the calls and their arguments
// from every SZ Chat variant, including debug. Never modify the shared checkout.
val privateBridge = layout.buildDirectory.dir("privateBridge")
project(":friends") {
    pluginManager.withPlugin("com.android.library") {
        extensions.getByType<com.android.build.api.variant.LibraryAndroidComponentsExtension>().finalizeDsl { library ->
            val sources = library.sourceSets.getByName("main").java
            val original = sources.directories.toList()
            val prepare = tasks.register<Sync>("preparePrivateBridge") {
                from(original)
                into(privateBridge)
                filteringCharset = "UTF-8"
                filesMatching("**/*.kt") {
                    val log = Regex("""\b(?:android\.util\.)?Log\.(?:v|d|i|w|e|wtf|println)\s*\(""")
                    filter { line: String -> log.replace(line) { "if (false) " + it.value } }
                }
            }
            sources.setSrcDirs(listOf(privateBridge))
            tasks.named("preBuild").configure { dependsOn(prepare) }
        }
    }
}


// Only compile the client UI classes we use. No Telegram account, services or native engine.
val telegram = file("../TMessagesProj/src/main")
val uiSources by tasks.registering(Sync::class) {
    from(telegram) {
        include("java/org/telegram/ui/Components/ScaleStateListAnimator.java")
        include("java/org/telegram/ui/Components/EditTextSuggestionsFix.java")
        include("java/org/telegram/ui/Components/CubicBezierInterpolator.java")
        // The waves and the dust of a voice recording. They only ask Telegram's settings for the screen and for saving power.
        filesMatching(listOf("**/BlobDrawable.java", "**/Stardust.java")) {
            filter { line: String -> if (line.startsWith("import org.telegram.messenger.")) "" else line
                .replace("LiteMode.FLAG_CALLS_ANIMATIONS", "-1").replace("liteFlag >= 0 && !LiteMode.isEnabled(liteFlag)", "false")
                .replace("AndroidUtilities.dp(16)", "16 * density()").replace("AndroidUtilities.density", "density()")
                .replace("public class Stardust {", "public class Stardust { private static float density() { return android.content.res.Resources.getSystem().getDisplayMetrics().density; }") }
        }
        include("java/org/telegram/ui/Components/BlobDrawable.java", "java/org/telegram/ui/Components/Stardust.java")
        include("res/drawable/outline_profile_*_24.xml", "res/drawable/filled_profile_*_24.xml", "res/drawable/*_profile_photo.xml")
        include("res/drawable/outline_search_1_24.xml", "res/drawable-*/miniplayer_close.webp")
        include("res/drawable/send_plane_24.xml", "res/drawable/filled_fab_compose_32.xml", "res/drawable/settings_*.xml", "res/drawable-*/lock_round_shadow.9.png")
        include("assets/day.attheme", "assets/night.attheme", "assets/countries.txt", "res/raw/default_pattern.svg")
        for (icon in listOf("msg_view_file", "msg_shareout", "media_mute", "media_unmute", "msg_arrow_back", "msg_contacts", "msg_settings", "msg_edit", "msg_search", "msg_go_up", "msg_go_down",
                "input_attach", "msg_send", "msg_addcontact", "ic_ab_other", "msg_reply_small", "input_reply", "group_edit", "msg_forward",
                "msg_cancel", "msg_delete", "msg_retry", "msg_download", "input_mic", "input_done",
                "ic_play", "ic_pause", "msg_pin", "msg_unpin", "msg_markread", "msg_markunread",
                "msg_archive", "msg_unarchive", "list_pin", "list_mute", "pagedown", "chats_archive", "msg_palette", "msg_brightness_high", "msg_brightness_low",
                "msg_videocall", "msg_screencast", "msg_screencast_off", "msg_photo_switch2",
                "msg_calls", "msg_endcall", "msg_voice_muted", "msg_voice_unmuted",
                "msg_call_speaker", "msg_call_earpiece", "msg_gallery", "msg_location", "msg_groups", "msg_groups_create",
                "msg_addphoto", "msg_link", "msg_limit_links", "msg_qrcode", "msg_notifications", "msg_newphone", "msg_filled_storageusage", "msg_info",
                "msg_folders", "msg_addfolder", "msg_removefolder", "msg_bot", "msg_check_s", "chats_undo", "msg_copy", "msg_select", "msg_openin", "msg_saved", "msg_translate", "msg_permissions",
                "input_smile", "input_keyboard", "smiles_tab_*", "menu_sticker_add", "msg_unfave", "msg_emoji_*", "media_crop", "media_draw", "pagedown", "list_check",
                "list_halfcheck", "msg_halfcheck", "msg_mute*", "msg_shareout", "msg_photos", "msg_filehq", "msg_filled_data_photos", "msg_filled_data_files", "filled_link", "chat_calls_incoming", "chat_calls_outgoing", "msg_filled_data_voice", "msg_silent", "msg_pinnedlist",
                "msg_sendfile", "msg_photo_rotate", "msg_photo_flip", "msg_photo_blur",
                // Only for the pictures of folders and groups.
                "msg_jobtitle", "msg_work", "msg_smile_status", "msg_input_like", "msg_fave", "msg_input_gift", "msg_emoji_food", "menu_shop",
                "menu_cashtag", "msg_payment_card", "msg_emoji_travel", "msg_payment_delivery", "msg_map", "msg_language", "msg_satellite",
                "menu_intro", "msg_log", "msg_calendar2", "msg_recent", "msg_report_drugs", "msg_emoji_cat", "msg_emoji_activities", "menu_random",
                "files_music", "msg_mask", "msg_camera", "msg2_devices", "msg_emoji_objects", "msg_stats", "msg_channel", "msg2_email",
                "msg_secret", "filled_fire", "msg2_battery", "msg_emoji_flags")) {
            include("res/drawable-*/$icon.webp")
        }
    }
    into(layout.buildDirectory.dir("telegram"))
}
tasks.named("preBuild") { dependsOn(uiSources) }

// Only the word list itself, not the notes kept beside it.
val friendsWords by tasks.registering(Sync::class) {
    from("../../stack/apps/pdf/portable/friends/service/identity/wordlist") { include("friends-id-words-v1.txt") }
    into(layout.buildDirectory.dir("wordlist"))
}
tasks.named("preBuild") { dependsOn(friendsWords) }

android {
    namespace = "org.telegram.friends"
    compileSdk = 37
    defaultConfig {
        applicationId = "app.shenzhen.messenger"
        minSdk = 29
        targetSdk = 36
        testInstrumentationRunner = "org.telegram.friends.RoutePreviewTest"
        versionCode = 169
        buildConfigField("boolean", "UPDATE_TEST", "false")
        buildConfigField("boolean", "UPDATE_ENABLED", "false")
        buildConfigField("String", "UPDATE_BASE", "\"https://github.com/casimir-engineering/sz-chat/releases/latest/download/\"")
        buildConfigField("String", "UPDATE_KEY", "\"MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEw6/tX30nugT2QETh/Yifwnl21pIq8ots/CIJ135mHIR0J9jir6B1Ud4p3UdeNk9yKJKCLh2iLnAvJ7aVxa6sSw==\"")
        buildConfigField("String", "OPENROUTER", "\"https://openrouter.ai/api/v1/chat/completions\"")
        buildConfigField("String", "OPENROUTER_IMAGES", "\"https://openrouter.ai/api/v1/images\"")
        versionName = "0.5-dev"
        ndk { abiFilters += "arm64-v8a" }
    }
    // A stand-in on the Mac for trying what needs a key. Only the debug build can have one.
    buildTypes.getByName("debug") {
        providers.gradleProperty("szOpenRouterTest").orNull?.let { address ->
            require(address.matches(Regex("""http://10[.]0[.]2[.]2:[0-9]{1,5}/chat""")))
            buildConfigField("String", "OPENROUTER", "\"$address\"")
            buildConfigField("String", "OPENROUTER_IMAGES", "\"${address.removeSuffix("/chat")}/images\"")
        }
    }
    buildTypes.create("preview") {
        initWith(buildTypes.getByName("release"))
        buildConfigField("boolean", "UPDATE_ENABLED", "true")
        signingConfig = signingConfigs.getByName("debug")
        matchingFallbacks += "release"
        isDebuggable = false
    }
    // Test inputs are never consulted by the installed preview variant.
    buildTypes.create("updaterTest") {
        initWith(buildTypes.getByName("debug"))
        applicationIdSuffix = ".updatertest"
        matchingFallbacks += "debug"
        val base = providers.gradleProperty("szUpdateTestBase").orElse("http://127.0.0.1:8086/casimir-engineering/sz-chat/releases/latest/download/").get()
        val key = providers.gradleProperty("szUpdateTestKey").orElse("").get()
        require(base.matches(Regex("""http://(127[.]0[.]0[.]1|10[.]0[.]2[.]2):[0-9]{1,5}/casimir-engineering/sz-chat/releases/latest/download/""")))
        require(key.matches(Regex("[a-zA-Z0-9+/=]{0,256}")))
        buildConfigField("boolean", "UPDATE_ENABLED", "true")
        buildConfigField("boolean", "UPDATE_TEST", "true")
        buildConfigField("String", "UPDATE_BASE", "\"$base\"")
        buildConfigField("String", "UPDATE_KEY", "\"$key\"")
    }
    sourceSets["main"].apply {
        java.srcDir("build/telegram/java")
        resources.srcDir("build/wordlist")
        assets.srcDir("build/telegram/assets")
        res.srcDir("build/telegram/res")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true; buildConfig = true }
    // Only the decoder for updates that hold just what changed.
    ndkVersion = "28.2.13676358"
    externalNativeBuild { cmake { path("src/main/cpp/CMakeLists.txt"); version = "3.22.1" } }
    // Cargo already stripped it. Ship the very file that was built and checked.
    packaging { jniLibs { keepDebugSymbols += "**/libszfriends_android.so" } }
}
kotlin { compilerOptions { jvmTarget.set(JvmTarget.JVM_17) } }

dependencies {
    implementation(project(":friends"))
    implementation("com.google.zxing:core:3.5.4")
    implementation("cz.adaptech.tesseract4android:tesseract4android:4.9.0")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.appfunctions:appfunctions:1.0.0")
    ksp("androidx.appfunctions:appfunctions-compiler:1.0.0")
    implementation("io.coil-kt.coil3:coil-compose:3.3.0")
    implementation("io.coil-kt.coil3:coil-svg:3.3.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20180813")
}

androidComponents.onVariants(androidComponents.selector().withBuildType("updaterTest")) { variant ->
    val build = providers.gradleProperty("szUpdateTestBuild").orElse("1000").map { it.toInt() }
    variant.outputs.forEach { it.versionCode.set(build) }
}
