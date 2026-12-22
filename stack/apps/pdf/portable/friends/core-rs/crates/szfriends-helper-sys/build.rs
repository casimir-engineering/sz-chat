//! Compiles the macOS glue (`src/macos/*.m`, Objective-C with ARC) and links the frameworks it calls. Nothing is
//! built for any other target.

fn main() {
    const SOURCES: [&str; 11] = [
        "glue.m",
        "sink.m",
        "connection.m",
        "nearby.m",
        "resolve.m",
        "bluetooth.m",
        "bluetooth_central.m",
        "bluetooth_channel.m",
        "status.m",
        "media.m",
        "notify.m",
    ];
    // The picture checks the Objective-C helper runs on every photo (plain C, shared with it).
    const AVATARS: [&str; 3] = ["SZFriendsJPEG.c", "SZFriendsImageEnds.c", "SZFriendsImageBytes.h"];
    const HEADERS: [&str; 4] = ["glue.h", "nearby_internal.h", "network_internal.h", "bluetooth_internal.h"];
    for file in SOURCES.iter().chain(&HEADERS) {
        println!("cargo:rerun-if-changed=src/macos/{file}");
    }
    for file in AVATARS {
        println!("cargo:rerun-if-changed=../../../avatars/{file}");
    }
    // A test build for someone's own Mac posts without sound, as the Objective-C helper's FRIENDS_TEST_BUILD_FLAGS and
    // the phones' SZFRIENDS_TEST_SILENT_NOTIFICATIONS do.
    println!("cargo:rerun-if-env-changed=SZFRIENDS_TEST_SILENT_NOTIFICATIONS");
    println!("cargo:rerun-if-env-changed=FRIENDS_TEST_BUILD_FLAGS");
    let silent = std::env::var_os("SZFRIENDS_TEST_SILENT_NOTIFICATIONS").is_some()
        || std::env::var("FRIENDS_TEST_BUILD_FLAGS").is_ok_and(|f| f.contains("SZFRIENDS_TEST_SILENT_NOTIFICATIONS=1"));
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    // Included as "avatars/SZFriendsImageBytes.h" from the friends directory, as the Objective-C helper does.
    let friends = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    cc::Build::new()
        .files(AVATARS.iter().filter(|f| f.ends_with(".c")).map(|file| friends.join("avatars").join(file)))
        .include(&friends)
        .flag("-std=c99")
        .flag("-Wall")
        .warnings_into_errors(true)
        .compile("szfriends_mac_avatars");
    cc::Build::new()
        .files(SOURCES.iter().map(|file| format!("src/macos/{file}")))
        .include(&friends)
        .define("SZFRIENDS_TEST_SILENT_NOTIFICATIONS", if silent { "1" } else { "0" })
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .flag("-Wall")
        .flag("-Wextra")
        .warnings_into_errors(true)
        .compile("szfriends_mac_glue");
    for framework in [
        "Foundation",
        "Security",
        "IOKit",
        "Network",
        "LocalAuthentication",
        "CoreFoundation",
        "CoreBluetooth",
        "CoreWLAN",
        "CoreGraphics",
        "ImageIO",
        "QuickLookThumbnailing",
        "UniformTypeIdentifiers",
        "UserNotifications",
        "CoreServices",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
