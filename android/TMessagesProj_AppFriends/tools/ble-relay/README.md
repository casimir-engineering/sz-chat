# Bluetooth relay check on three Android emulators

Use three disposable Android 12 or newer emulators on the same virtual Bluetooth network. Give SZ Chat on the middle emulator Bluetooth permission, enable BitChat forwarding and leave it visible. Keep other BitChat advertisers off this test network. The clients connect to the first advertiser with the BitChat service UUID.

The probe uses synthetic BitChat v1 packets. The two addressed controls contain opaque bytes with the encrypted data type. The other writes are an unaddressed public packet with a dummy signature and an exact replay. The receiver must see exactly the two addressed packets, byte for byte, with TTL reduced from three to two. The second control checks that the connection survived. This exercises scanning, GATT and the app’s relay filter. It cannot verify Noise decryption or interoperability with an independent BitChat client.

Use JDK 21, Android SDK platform 36, build tools 36.0.0 and Python 3. From this folder, run the following with the relay, sender and receiver serials in that order.

```sh
./build.sh
./run-test.sh emulator-5646 emulator-5642 emulator-5648
```

The runner checks all three emulator identities before installing its test APK on the sender and receiver. It grants Bluetooth scan and connect permissions to the probe and filters logs by run. It leaves SZ Chat installed on the middle emulator. The local signing key in the ignored out directory is disposable and only signs this probe.
