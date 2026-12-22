# Publishing engineering.casimir:shenzhen-friends

How Friends for Android is built and published for other developers (ADR 0031; the developers' guide is
[../README.md](../README.md)). Our own apps keep vendoring the library with `../tools/vendor.sh`.

## What is published

One Maven artifact, `engineering.casimir:shenzhen-friends:<version>`: the AAR (Kotlin half, facade, Compose entry
points, `libszfriends_android.so` for arm64-v8a and x86_64, the panel's page, the licence and every notice in
`assets/friends-licenses`), its sources jar, its POM (dependencies on Compose, coroutines, Coil; Apache-2.0) and
Gradle module metadata, each with its checksums.

The version is the helper build number from `apps/pdf/portable/Makefile` of the Shenzhen apps repository
(MAC_VERSION 26.12.8, MAC_BUILD 14: `26120814`). Every change to Friends raises MAC_BUILD before a release
(`tools/check-friends-number.sh`), so one version is one build; a published version is never replaced.

## Where

The `gh-pages` branch of [casimir-engineering/shenzhen-friends](https://github.com/casimir-engineering/shenzhen-friends),
served by GitHub Pages at `https://casimir-engineering.github.io/shenzhen-friends`. Anyone's Gradle reads it with no
account or token, which GitHub Packages does not allow (it asks for a token even for public packages).

The library is built in the Shenzhen apps repository, where its sources live beside what it is built from
(`apps/pdf/ext/libdatachannel`, the panel's sources in `apps/3d/src`); shenzhen-friends is a mirror of
`apps/pdf/portable/friends` (`tools/friends-mirror.sh`) and the place the library is released.

## Building locally (no publishing)

```sh
apps/pdf/portable/friends/android/tools/package.sh
```

Builds the native libraries (`core-rs/tools/android-so.sh arm64-v8a x86_64`), the panel, the notices and the AAR,
and writes the artifact into `apps/pdf/portable/build/friends/android/maven`. `--no-so-build` reuses the native
libraries already built; `--dirty` packages uncommitted changes as `<number>-dirty`, for trying only; `--repo <folder>`
writes elsewhere. The example builds against that folder with `-PfriendsRepo`:

```sh
cd apps/pdf/portable/friends/examples/android
./gradlew -PfriendsRepo=../../../build/friends/android/maven :app:assembleDebug
```

## Publishing

```sh
apps/pdf/portable/friends/android/tools/publish.sh          # dry run: builds, shows what would be pushed
apps/pdf/portable/friends/android/tools/publish.sh --go     # pushes the new version to gh-pages
```

It requires a clean checkout whose commit is on `origin/main`, a passing `tools/check-friends-number.sh`, and a
version not yet published. It clones `gh-pages`, lets Gradle write the new version into it (which updates
`maven-metadata.xml`), and with `--go` commits and pushes. Pages serves it within a minute or two. Then raise the
version in the developers' guide and in the example's `app/build.gradle.kts`, and run `tools/friends-mirror.sh`.

The first publish made the branch; Pages serves it since (Settings › Pages: branch `gh-pages`, folder `/`).

## Later: Maven Central

To appear without the extra `maven(...)` line in people's builds, publish to Maven Central as well. It needs: a
Central Portal account; the namespace `engineering.casimir`, verified with a DNS TXT record on `casimir.engineering`;
a GPG key to sign every file; and a javadoc jar (an empty one is accepted). The POM already carries the name,
description, URL, licence, developer and SCM Central asks for.
