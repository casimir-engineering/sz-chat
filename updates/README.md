# SZ Chat releases

SZ Chat checks the latest public [GitHub release](https://github.com/casimir-engineering/sz-chat/releases/latest) for signed update manifests. The release includes the Android ARM64 APK and Apple Silicon macOS ZIP. The iOS development target has no release channel.

## Package a release

Keep the P-256 release private PEM on the offline signing machine. Use Python 3.9 or later and OpenSSL or LibreSSL. To export the release public PEM, use `openssl pkey -in "$RELEASE_KEY" -pubout -out "$RELEASE_PUBLIC_KEY"`. Compare the output of `openssl pkey -pubin -in "$RELEASE_PUBLIC_KEY" -outform DER | openssl base64 -A` with the Android pin in [build.gradle.kts](../android/TMessagesProj_AppFriends/build.gradle.kts) and the macOS pin in [MacUpdateFeed.swift](../desktop/SZChat/MacUpdateFeed.swift). The platform signing identities are independent of the manifest key.

Choose a higher build number for each changed platform and update `SZCHAT_RELEASE` in the Friends helper. After building the signed preview APK and signed Mac bundle, run the release preflight and packager from the workspace root. The Android SDK build tools and their Java runtime must be available.

```sh
python3 -B updates/prepare-release.py --key "$RELEASE_KEY" --stage "$RELEASE_STAGE"
```

The default inputs are `android/TMessagesProj_AppFriends/build/outputs/apk/preview/SZMessenger-preview.apk` and `desktop/out/szchat/SZ Chat.app`. The script checks both actual build numbers against the source versions and Friends release hint, checks the embedded update pins against the supplied key, and compares the installers' signing identities, including the Mac helper, with the previous release. Its default reference installers are in `dist/0.5/`. Override them with `--previous-apk` and `--previous-mac` when using a different release. Pass `--previous-assets` to enforce monotonic builds against the previous signed manifests. Run `python3 -B updates/prepare-release.py --check` to check the built apps without a signing key or staging directory.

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

Upload the four verified files to one draft release in the client-configured repository. After checking the draft, publish it as the latest public release. Upload these files under their exact names.

| Android ARM64 | Apple Silicon macOS |
| --- | --- |
| `SZChat-android-arm64.json` | `SZChat-macos-arm64.json` |
| `SZChat-android-arm64.apk` | `SZChat-macos-arm64.zip` |

Use simple release tags such as `v0.5.0-preview.1` and publish as Latest so both clients can resolve the URL. Keep published tags and their assets immutable so clients can resume downloads. Publish corrections in a new tag with a higher build. Check the latest manifest URL for each platform after release and verify an installation with an existing correctly signed client.

## Feed format

Clients obtain `SZChat-{platform}.json` via the repository's `releases/latest/download/` URL, then download that release's corresponding APK or ZIP by tag. Each JSON envelope carries `payload` and `signature` as standard Base64 and is at most 16 KiB. The DER signature uses ECDSA P-256 with SHA-256 over the exact decoded UTF-8 payload bytes. The payload keeps its existing fields `schema` (1), `platform`, `build`, `version`, `size`, `sha256` (lowercase hex), `file`, and `notes`. The signed `file` is the canonical build name such as `29.apk` or `31.zip`. The upload asset uses the stable platform name shown above. Clients verify the manifest signature and build and the installer's size, digest and platform signature.

## Local verification

The loopback GitHub emulator serves test assets through latest-to-tagged and tagged-to-asset redirects. It supports HEAD and ranged downloads. It binds only to 127.0.0.1. This disposable artifact is for metadata and HTTP tests.

```sh
test_dir=$(mktemp -d)
openssl ecparam -name prime256v1 -param_enc named_curve -genkey -noout -out "$test_dir/key.pem"
openssl pkey -in "$test_dir/key.pem" -pubout -out "$test_dir/public.pem"
printf 'disposable release test artifact\n' > "$test_dir/fixture.apk"
python3 -B updates/package_release.py --stage "$test_dir/preview-0.5-29" \
  --key "$test_dir/key.pem" --platform android-arm64 --build 29 \
  --version 0.5 --artifact "$test_dir/fixture.apk"
python3 -B updates/github_emulator.py --root "$test_dir" --tag preview-0.5-29 --port 8086
```

The manifest is under `http://127.0.0.1:8086/casimir-engineering/sz-chat/releases/latest/download/SZChat-android-arm64.json`. Switch the latest release in a test by replacing the `latest-tag` file under the fixture root with the desired tag and a newline. The earlier tag stays available for tagged downloads.

For installation tests, supply a native artifact signed with the platform's test identity and a client configured with the loopback origin and disposable public key. The [Android emulator test](../android/TMessagesProj_AppFriends/tools/check-updater.py) builds and serves a signed higher build of the isolated updater-test variant. The [macOS test](../desktop/SZChat/tests/update.py) exercises the update flow with an isolated origin and temporary keys.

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
