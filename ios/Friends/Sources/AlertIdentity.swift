import CryptoKit
import Foundation
import Security

extension LocalVault {
    func alertID(thread: String) -> String {
        let subkey = HKDF<SHA256>.deriveKey(inputKeyMaterial: key, salt: context,
            info: Data("SZ Chat notification v1".utf8), outputByteCount: 32)
        return Data(HMAC<SHA256>.authenticationCode(for: Data(thread.utf8), using: subkey)).base64EncodedString()
    }
}

extension LocalVault {
    // A group alert can be replaced while a user is interacting with it.
    // Retain the exact cursor on the alert, bound to this account and thread.
    private var cursorKey: SymmetricKey {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: key, salt: context,
            info: Data("SZ Chat group cursor v1".utf8), outputByteCount: 32)
    }

    func groupAlertCursor(thread: String, history: String) -> String? {
        guard GroupChat.rawID(thread) != nil, history.hasPrefix("h"),
              let sequence = Int64(history.dropFirst()), sequence > 0 else { return nil }
        let payload = withUnsafeBytes(of: sequence.bigEndian) { Data($0) }
        return try? AES.GCM.seal(payload, using: cursorKey, authenticating: Data(thread.utf8))
            .combined?.base64EncodedString()
    }

    func groupHistoryID(thread: String, cursor: String) -> String? {
        guard GroupChat.rawID(thread) != nil, cursor.utf8.count == 48,
              let bytes = Data(base64Encoded: cursor), let box = try? AES.GCM.SealedBox(combined: bytes),
              let raw = try? AES.GCM.open(box, using: cursorKey, authenticating: Data(thread.utf8)),
              raw.count == 8 else { return nil }
        let sequence = raw.withUnsafeBytes { $0.loadUnaligned(as: Int64.self).bigEndian }
        return sequence > 0 ? "h" + String(sequence) : nil
    }
}

/// What the notices of a chat are called here. It says nothing about the chat, and is the same while the phone is
/// locked, when the key of the saved state can’t be read.
enum NoticeNames {
    private static var key: SymmetricKey?

    static func name(_ thread: String, account: String) -> String? {
        guard !account.isEmpty, let key = key ?? read() else { return nil }
        self.key = key
        let own = HKDF<SHA256>.deriveKey(inputKeyMaterial: key, salt: Data(account.utf8), info: Data("SZ Chat notification v2".utf8), outputByteCount: 32)
        return Data(HMAC<SHA256>.authenticationCode(for: Data(thread.utf8), using: own)).base64EncodedString()
    }

    private static func read() -> SymmetricKey? {
        let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "app.shenzhen.messenger.local",
                                    kSecAttrAccount as String: "notice-names-v1", kSecAttrSynchronizable as String: false]
        var lookup = query
        lookup[kSecReturnData as String] = true
        var result: CFTypeRef?
        switch SecItemCopyMatching(lookup as CFDictionary, &result) {
        case errSecSuccess:
            guard let bytes = result as? Data, bytes.count == 32 else { return nil }
            return SymmetricKey(data: bytes)
        case errSecItemNotFound:
            let fresh = SymmetricKey(size: .bits256)
            var add = query
            add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            add[kSecValueData as String] = fresh.withUnsafeBytes { Data($0) }
            return SecItemAdd(add as CFDictionary, nil) == errSecSuccess ? fresh : nil
        default: return nil
        }
    }
}
