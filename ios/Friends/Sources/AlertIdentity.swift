import CryptoKit
import Foundation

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
