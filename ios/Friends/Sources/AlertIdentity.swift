import CryptoKit
import Foundation

extension LocalVault {
    func alertID(thread: String) -> String {
        let subkey = HKDF<SHA256>.deriveKey(inputKeyMaterial: key, salt: context,
            info: Data("SZ Chat notification v1".utf8), outputByteCount: 32)
        return Data(HMAC<SHA256>.authenticationCode(for: Data(thread.utf8), using: subkey)).base64EncodedString()
    }
}
