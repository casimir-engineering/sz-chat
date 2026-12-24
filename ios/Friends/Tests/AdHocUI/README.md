# Ad hoc updater UI fixture

This standalone SwiftUI app compiles `Sources/AppUpdates.swift` and
`Sources/AdHocUpdates.swift` with `SZ_ADHOC` into a disposable simulator target.
It creates `AppUpdates(fixture: true)`, which supplies installed build 23 and
signed-like update 0.5.1 (24). The updater's simulated `installLink()` returns
the deterministic landing URL, from which `install` makes the link for iOS. The app replaces SwiftUI's `openURL` handler and
renders the captured URL; it does not open a browser or make a network request.

The UI test opens **App updates**, checks **Check for updates**, taps **Update
now**, and verifies the exact link assembled from the fixture access value,
build number, and digest.

Run with:

```sh
./run.sh
```

The script creates a disposable iPhone 17 simulator, builds and runs the test,
records the UI transition with `simctl io recordVideo`, samples the recording
with `tools/animation_sheet.py`, then deletes the simulator. Build products,
recording, logs, and annotated frames stay in a fresh `/tmp/sz-adhoc-ui.*`
directory. It never targets an existing simulator.

The expected frames are the fixture list with a single **App updates** row,
followed by settings showing **0.5.0 (23)** and **0.5.1 (24)**, then the
intercepted `itms-services` link after **Update now**. The default navigation
transition should not clip the row or settings title, expose a system browser,
or show a partially drawn URL.
