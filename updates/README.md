# SZ Chat releases

SZ Chat checks the latest public [GitHub release](https://github.com/casimir-engineering/sz-chat/releases/latest) for signed update manifests. The release includes the Android ARM64 APK and Apple Silicon macOS ZIP. Android build 30 and Mac build 32 add HTTPS fallback for update checks and downloads. iOS has a separate [ad hoc channel for registered devices](#private-iphone-releases). Keep raw IPAs, access links, provisioning profiles and private keys out of GitHub. Development builds keep their [own installation path](../ios/Friends/README.md#iphone-updates).

## Upgrade path

Android 29 and Mac 31 have GitHub-only updaters. If GitHub is blocked, those installations need a manual upgrade to a correctly signed mirror-capable client. Older previews need a manual upgrade regardless of network access. Keep the existing app data. A desktop app must be running to check for updates. A connected Friends peer can advertise a higher build to trigger a check. Publishing alone sends no device push.

## Signed mirrors

The clients have two fixed HTTPS roots from Friends host list v4. They look for a new version on GitHub first, then on the mirrors as needed. The package comes from all three at once, in pieces of 4 MiB, so a slow source holds up nobody. If the finished file is wrong, or no source gives parts of it, they fetch it again from one source after the other. No peer can select an update URL. Mirror responses cannot redirect. A configured address does not guarantee that a mirror has synced a particular release. Check each origin separately.

- `https://friends.meerkat.orgabots.com/sz-chat/`
- `https://friends-iroh.numberslabs.com/sz-chat/`

Append the appropriate path to either root. The build directory comes from the signed manifest. The examples below use Android 30 and Mac 32.

| Platform | Manifest path | Example package path |
| --- | --- | --- |
| Android ARM64 | `latest/SZChat-android-arm64.json` | `builds/30/SZChat-android-arm64.apk` |
| Mac ARM64 | `latest/SZChat-macos-arm64.json` | `builds/32/SZChat-macos-arm64.zip` |
| Windows x64 | `latest/SZChat-windows-x64.json` | `builds/41/SZChat-windows-x64.exe` |
| Linux x64 | `latest/SZChat-linux-x64.json` | `builds/101/SZChat-linux-x64.AppImage` |

Run `python3 -B updates/mirror.py "$MIRROR_ROOT"` under an unprivileged account to pull public GitHub assets. The mirror needs only the public key in [release-public.pem](release-public.pem). Keep the release signing key off the hosts. Serve the manifest and package paths over HTTPS with byte-range support. The mirror verifies each included platform before switching its `latest` symlink. When a release omits Windows or Linux, the mirror keeps that platform's last published manifest and package, if available. It rejects older builds and changes to a published build’s digest, and retains the last three packages per platform.

Clients independently verify the signed metadata, package size, SHA-256 and any platform signing identity. A resumed download must match the complete signed file even if its bytes came from multiple sources. These are caches of public releases. They do not carry call media or hold private message data as part of the update flow.

## Only what changed

Android and Mac packages come with differences from up to five earlier builds, `SZChat-<platform>-from-<build>.zst`, beside the package on GitHub and on the mirrors. `updates/deltas.py` makes them with `zstd --patch-from`, for Android between the APKs and for the Mac between the unpacked apps, each written into one file in a fixed order. The signed manifest names them in `deltas`: format, build, SHA-256 of the installed app that it starts from, size and SHA-256 of the file. For the Mac, `target` has the size and SHA-256 of what it leads to.

An app that finds its own build there fetches the difference, makes the new app from the installed one, and checks the result by the signed SHA-256 and the signing identity, like a whole package. If anything is not as expected, it fetches the whole package. Apps from before this ignore the two fields.

`package_release.py --bases <folder>` makes the differences from the earlier packages in that folder, named by build. `release.py --differences` does it with the last three, which it keeps. The mirrors must have the `updates/*.py` of this version before a manifest with `deltas` is published: older ones refuse it.

## Package a release

Keep the P-256 release private PEM on the offline signing machine. Use Python 3.9 or later and OpenSSL or LibreSSL. To export the release public PEM, use `openssl pkey -in "$RELEASE_KEY" -pubout -out "$RELEASE_PUBLIC_KEY"`. Compare the output of `openssl pkey -pubin -in "$RELEASE_PUBLIC_KEY" -outform DER | openssl base64 -A` with the Android pin in [build.gradle.kts](../android/TMessagesProj_AppFriends/build.gradle.kts) and the macOS pin in [MacUpdateFeed.swift](../desktop/SZChat/MacUpdateFeed.swift). The platform signing identities are independent of the manifest key.

Choose a higher build number for each changed platform when work on a version starts. With the next change to the Friends helper, set `SZCHAT_RELEASE` (Android build, Mac build) in `szfriends-helper/src/service/routes/status.rs` to the builds that will carry it. Devices tell each other about new builds with it. The release preflight only notes a lower number: those builds are then found by the daily check. Never build the helper again just for this. After building the signed preview APK and signed Mac bundle, run the release preflight and packager from the workspace root. The Android SDK build tools and their Java runtime must be available.

Say which Friends library a build has with two values, both taken in `stack/apps/pdf/portable/friends/core-rs`. The first covers the sources, the second the two files that the first leaves out:

```sh
find crates vendor -type f | sort | xargs shasum -a 256 | shasum -a 256
shasum -a 256 Cargo.toml Cargo.lock
```

```sh
python3 -B updates/prepare-release.py --key "$RELEASE_KEY" --stage "$RELEASE_STAGE"
```

The default inputs are `android/TMessagesProj_AppFriends/build/outputs/apk/preview/SZMessenger-preview.apk` and `desktop/out/szchat/SZ Chat.app`. The script checks both actual build numbers against the source versions and Friends release hint, checks the embedded update pins against the supplied key, and compares the installers' signing identities, including the Mac helper, with the previous release. Its default reference installers are in `dist/0.5/`. Override them with `--previous-apk` and `--previous-mac` when using a different release. Pass `--previous-assets` to enforce monotonic builds against the previous signed manifests. Before it zips the Mac app, the script sends it to Apple to be notarized, waits for the answer, staples the ticket to the app and checks that Gatekeeper accepts it. This needs a network connection and a `notarytool` keychain profile, `shenzhenpdf-notary` unless `NOTARY_PROFILE` names another. If Apple refuses the app, the script shows Apple's log and stops before anything is signed or staged. The app in `desktop/out/szchat` is stapled in place.

The Windows installer comes from the [Windows workflow](../.github/workflows/windows.yml), which runs on GitHub because the app needs Microsoft's compiler. Once the sources are on `main`, build it there and fetch it:

```sh
gh workflow run windows.yml -R casimir-engineering/sz-chat --ref main
gh run watch -R casimir-engineering/sz-chat "$RUN"
gh run download -R casimir-engineering/sz-chat "$RUN" -n installer -D "$WINDOWS_DIRECTORY"
```

Pass it with `--windows "$WINDOWS_DIRECTORY/SZChat-windows-x64.exe"` and, if wanted, `--windows-notes`. Its version and build are read from the installer. Clients look for updates in the newest release only, so every release needs the two Windows files. Without `--windows`, the script takes them from `--previous-assets`. The installer has no Authenticode signature yet.

For Linux, use the verified AppImage from the Linux packaging workflow. Stage it with `package_release.py --platform linux-x64` and the verified build and version. The signed package is a full AppImage. Use the exact case `AppImage` in its name. The release coordinator's `--linux` option takes the signed manifest and package directory. Later releases carry both assets forward. Build 101 is a manual-install preview. For systems without FUSE, see [AppImage extract-and-run](https://docs.appimage.org/user-guide/troubleshooting/fuse.html#extract-and-run-type-2-appimages).

Run `python3 -B updates/prepare-release.py --check` to check the built apps without a signing key or staging directory. It sends nothing to Apple.

For manual packaging or test fixtures, stage the two installers separately using their actual version names and build numbers.

```sh
python3 -B updates/package_release.py --stage "$RELEASE_STAGE" --key "$RELEASE_KEY" \
  --platform android-arm64 --build "$ANDROID_BUILD" --version "$RELEASE_VERSION" \
  --artifact "$ANDROID_APK"

python3 -B updates/package_release.py --stage "$RELEASE_STAGE" --key "$RELEASE_KEY" \
  --platform macos-arm64 --build "$MACOS_BUILD" --version "$RELEASE_VERSION" \
  --artifact "$MACOS_ZIP"
```

Add `--notes` with up to 1,000 characters for in-app release notes. Add `--previous "$PREVIOUS_RELEASE_STAGE"` to check the new build against that platform's previous signed manifest. If a platform is unchanged, copy its existing manifest and artifact as a pair into the new release directory. The packager leaves existing release files in place and rejects collisions. If interrupted after it writes the artifact, rerun it with the same artifact bytes to complete the manifest.

Verify both asset pairs using the public PEM on the machine that will stage the GitHub release.

```sh
python3 -B updates/package_release.py --stage "$RELEASE_STAGE" \
  --verify --public-key "$RELEASE_PUBLIC_KEY"
```

Upload the verified files to one draft release in the client-configured repository. After checking the draft, publish it as the latest public release. Upload these files under their exact names.

| Android ARM64 | Apple Silicon macOS | Windows x64 | Linux x64 |
| --- | --- | --- | --- |
| `SZChat-android-arm64.json` | `SZChat-macos-arm64.json` | `SZChat-windows-x64.json` | `SZChat-linux-x64.json` |
| `SZChat-android-arm64.apk` | `SZChat-macos-arm64.zip` | `SZChat-windows-x64.exe` | `SZChat-linux-x64.AppImage` |

Use simple release tags such as `v0.5.0-preview.1` and publish as Latest so both clients can resolve the URL. Keep published tags and their assets immutable so clients can resume downloads. Publish corrections in a new tag with a higher build. Check the latest manifest URL for each platform after release and verify an installation with an existing correctly signed client.

## Feed format

Clients obtain `SZChat-{platform}.json` via the repository's `releases/latest/download/` URL, then download that release's corresponding APK, ZIP, EXE or AppImage by tag. Each JSON envelope carries `payload` and `signature` as standard Base64 and is at most 16 KiB. The DER signature uses ECDSA P-256 with SHA-256 over the exact decoded UTF-8 payload bytes. The payload keeps its existing fields `schema` (1), `platform`, `build`, `version`, `size`, `sha256` (lowercase hex), `file`, and `notes`. The signed `file` is the canonical build name such as `30.apk` or `100.AppImage`. The upload asset uses the stable platform name shown above. Clients verify the manifest signature and build, the package's size and digest, and any platform signing identity.

## Local verification

The loopback GitHub emulator serves test assets through latest-to-tagged and tagged-to-asset redirects. It supports HEAD and ranged downloads. It binds only to 127.0.0.1. This disposable artifact is for metadata and HTTP tests.

```sh
test_dir=$(mktemp -d)
openssl ecparam -name prime256v1 -param_enc named_curve -genkey -noout -out "$test_dir/key.pem"
openssl pkey -in "$test_dir/key.pem" -pubout -out "$test_dir/public.pem"
printf 'disposable release test artifact\n' > "$test_dir/fixture.apk"
python3 -B updates/package_release.py --stage "$test_dir/preview-0.5-30" \
  --key "$test_dir/key.pem" --platform android-arm64 --build 30 \
  --version 0.5 --artifact "$test_dir/fixture.apk"
python3 -B updates/github_emulator.py --root "$test_dir" --tag preview-0.5-30 --port 8086
```

The manifest is under `http://127.0.0.1:8086/casimir-engineering/sz-chat/releases/latest/download/SZChat-android-arm64.json`. Switch the latest release in a test by replacing the `latest-tag` file under the fixture root with the desired tag and a newline. The earlier tag stays available for tagged downloads.

For installation tests, supply a native artifact signed with the platform's test identity and a client configured with the loopback origin and disposable public key. The [Android emulator test](../android/TMessagesProj_AppFriends/tools/check-updater.py) builds and serves a signed higher build of the isolated updater-test variant. The [macOS test](../desktop/SZChat/tests/update.py) uses isolated origins and temporary keys to exercise blocked GitHub, captive portal responses, refused mirror redirects, cross-source resumption, stale releases and rollback. The loopback tests do not establish public mirror availability.

```sh
python3 -B -m unittest discover -s updates -v
```

## Android upgrade tests

Run from the Android app directory with the SDK, JDK 17 and ARM64 Google APIs emulator images for API 35 and 36 installed. Each run creates its own restricted emulator and ADB server. The updater-test package has a separate identity, a test-only hint receiver and a disposable release public key. The scheduled test asks JobScheduler to run the registered daily job immediately.

```sh
set -eu
qa=$(mktemp -d)
openssl ecparam -name prime256v1 -genkey -noout -out "$qa/test.pem"
pin=$(openssl pkey -in "$qa/test.pem" -pubout -outform DER | openssl base64 -A)
for build in 1000 1001; do
  ./build.sh :assembleUpdaterTest -PszUpdateTestKey="$pin" -PszUpdateTestBuild="$build"
  cp build/outputs/apk/updaterTest/SZMessenger-updaterTest.apk "$qa/$build.apk"
done
run_update_test() {
  python3 -B tools/check-updater.py --lower "$qa/1000.apk" --higher "$qa/1001.apk" --key "$qa/test.pem" "$@"
}
run_update_test
run_update_test --trigger scheduled --skip-negative
run_update_test --api 36 --tablet --trigger scheduled --interrupt-transfer --skip-negative
```

The authenticated status exchange has its own two-client test. Run `cargo test --locked -p szfriends-helper --test update_hint` from the Friends core-rs directory.

## Private iPhone releases

The ad hoc channel is for a limited set of registered test devices. Prepare it once on the signing Mac and configure both mirrors before issuing invitations. This is an optional addition to the Android and Mac release. Adding the source code does not publish an iPhone build or enable any server routes.

### Signing and packaging

1. Run `python3 -B ios/Friends/profiles.py --list` to see the registered devices, then `python3 -B ios/Friends/profiles.py --device "NAME"` with `--device` repeated for every iPhone that should get the app. It makes and installs the two ad hoc profiles, for `app.shenzhen.messenger` with production push and hotspot joining and for `app.shenzhen.messenger.ScreenBroadcast`, both with the `group.app.shenzhen.messenger.screen` App Group. `--add "NAME" UDID` registers a new iPhone first. The profiles end with the distribution certificate at the latest.
2. From the repository root, run `python3 -B ios/Friends/adhoc.py --check --push on --broadcast on`. Without the two options, the auto mode includes only provisioned features. The check is local and does not register devices.
3. Use Python 3.9 or newer with `cryptography>=42` for release packaging and the mirrors. Initialize two independent, private files once outside the checkout. Keep them across updates. Back them up securely. Never place them in the web root or release stage.

~~~sh
umask 077
export PRIVATE="$HOME/.sz-chat-adhoc"
mkdir -p "$PRIVATE"
export ACCESS="$PRIVATE/access"
export ENC="$PRIVATE/package.key"
python3 -B updates/ios_adhoc.py init --access-file "$ACCESS" --encryption-key "$ENC"
~~~

4. Increment `CURRENT_PROJECT_VERSION` in `ios/Friends/project.yml` for every changed IPA. The first release needs a higher number than any build already on the iPhones. Then `python3 -B updates/release-ios.py` builds, signs, encrypts and checks it and publishes nothing. With `--publish TAG --notes FILE` it also makes the GitHub release, with the current Android and Mac files carried forward, and waits for both mirrors. The packed files stay in `~/.sz-chat-adhoc/releases/BUILD`.

The same by hand: use the existing offline P-256 release key matching `updates/release-public.pem` through the `RELEASE_KEY` path. It must be a private owner-only PEM file used on the signing machine. With the signing environment and iOS toolchain configured, run the following commands in the same shell.

~~~sh
python3 -B ios/Friends/adhoc.py --access-file "$ACCESS" --push on --broadcast on
IPA=ios/Friends/DerivedData/AdHoc/SZChat-adhoc.ipa
STAGE=$(mktemp -d "$PRIVATE/release.XXXXXX")
python3 -B updates/ios_adhoc.py pack --ipa "$IPA" --key "$RELEASE_KEY" \
  --access-file "$ACCESS" --encryption-key "$ENC" --stage "$STAGE"
python3 -B updates/ios_adhoc.py verify --stage "$STAGE" \
  --access-file "$ACCESS" --encryption-key "$ENC"
~~~

5. Add **only** `SZChat-ios-adhoc.json` and `SZChat-ios-adhoc.enc` to the existing GitHub release process. Include the Android and Mac files too. A new Latest release needs to carry forward both iOS files unchanged if the iOS build is unchanged. A published build is immutable. Renew the provisioning profiles and ship a higher build before expiry.

The public JSON contains the signed bundle, platform, version, build, size, SHA-256 and expiry. AES-256-GCM protects the private archive on GitHub. Registered device IDs remain inside the embedded profile in the IPA. Anyone who has the private installation URL can download that IPA and inspect the profile, even if their iPhone cannot install it. Share invitations only with trusted testers.

### Serving the installer

Use the same two HTTPS origins as the public mirrors. Provision the access file and package decryption key privately on each mirror with owner-only permissions. The mirror account must be able to read them. Keep the release signing key exclusively on the signing Mac. Set `MIRROR_ROOT` to the directory mapped to `/sz-chat/` and `ORIGIN` to that mirror's HTTPS origin without a trailing slash. Run the pull on a timer under the unprivileged mirror account. Use a dedicated primary group shared with the web server. The feed creates directories with mode 0710 and files with mode 0640. Supply a writable staging directory outside the web root on the same filesystem through `--staging` if the root's parent is unsuitable. Keep the timer running even when GitHub is unreachable so expired installations are withdrawn. The owner’s script `~/FriendsKeys/deploy-ios-adhoc.sh` sets all of this up on both mirrors, checks it and puts the old web configuration back if anything fails. `--dry-run` only shows the change.

~~~sh
python3 -B updates/ios_adhoc.py pull --root "$MIRROR_ROOT" --origin "$ORIGIN" \
  --access-file "$ACCESS" --encryption-key "$ENC"
~~~

The iOS pull reads directly from GitHub. It uses its own `ios/` subtree, independent of the Android and Mac `latest` symlink. Restrict the HTTPS server to GET and HEAD for these paths, with no redirects, query strings, directory listings, request-path logging or shared caching. Disable any logs that include private paths, including CDN and error logs. Set `Cache-Control: private, no-store` and `Referrer-Policy: no-referrer`. Keep staging files and all other paths inaccessible.

| Path relative to /sz-chat/ | Content type |
|---|---|
| `ios/latest/SZChat-ios-adhoc.json` | `application/json` |
| `ios/{access}/{build}/{sha256}/index.html` | `text/html` |
| `ios/{access}/{build}/{sha256}/manifest.plist` | `application/xml` |
| `ios/{access}/{build}/{sha256}/SZChat.ipa` | `application/octet-stream` |

The access value and digest are each 64 lowercase hexadecimal characters. The build number is a positive decimal integer. Verify both mirrors over HTTPS before inviting testers. Avoid logging or copying access links into public tickets. If a link leaks, revoke the exposed paths on both mirrors, rotate the access value and package key, and distribute a fresh invitation for a higher build. Old clients will need the new invitation.

### First installation and updates

After both mirrors have synced, create a private invitation file on the signing Mac. Keep it outside the publish directory.

~~~sh
python3 -B updates/ios_adhoc.py invite --stage "$STAGE" --access-file "$ACCESS" \
  --encryption-key "$ENC" --output "$PRIVATE/invite-$(basename "$STAGE").txt"
~~~

Share one of the two private links with a registered tester. Open it in Safari, tap **Install on iPhone** and confirm the system prompt. The other link works if one mirror is unreachable. For subsequent updates, open **Settings → App updates → Update now** in the ad hoc app. It checks which private installer is available and opens its HTTPS page. A new build replaces the old one through iOS. Do not delete the existing app. An existing development install from the same team has the same application identifier and is replaced in the same way.

SZ Chat verifies the signed catalog locally, then checks the build and expiry. The mirror verifies both the signed catalog and the decrypted package digest. iOS handles the actual package download, verifies its Apple signature and provisioning, and controls installation. The app does not read back the bytes downloaded by the iOS installer. Keep the HTTPS servers trusted. Check the installed version from Settings after installation.

The app checks when active and requests a daily background refresh. Background scheduling is discretionary. An unsuccessful check is eligible for retry after one hour. There is no APNs requirement for the scheduled check. There is no silent install or immediate push when a release is published.

### Offline checks

Run `python3 -B updates/check_ios_release.py` on a Mac with Swift and the Python dependencies. It signs an ephemeral catalog for a synthetic IPA, follows local GitHub-style redirects, exercises both mirror layouts and checks the resulting package and manifest with the iOS parser. Run `python3 -B -m unittest discover -s updates` for release and mirror regression tests. The [disposable iOS fixture](../ios/Friends/Tests/AdHocUI/README.md) tests the Settings handoff without opening an external browser.

For a real distribution check, install two successive signed ad hoc builds on a registered phone. Verify the system prompt, new build number, chat retention and mirror fallback. A successful simulator run cannot establish these results.
