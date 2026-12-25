#include "ChatSecret.h"

#import <Foundation/Foundation.h>
#import <CommonCrypto/CommonCrypto.h>
#import <Security/Security.h>

#pragma clang diagnostic ignored "-Wdeprecated-declarations"

namespace ChatSecret {
namespace {

#ifdef SZCHAT_LOCAL_ONLY
NSString *const kService = @"app.shenzhen.szchat.local.translation";
NSString *const kFiles = @"app.shenzhen.szchat.local.assistant";
#else
NSString *const kService = @"app.shenzhen.szchat.translation";
NSString *const kFiles = @"app.shenzhen.szchat.assistant";
#endif

// No window of the system’s while this is alive, for the keychain’s password or anything else.
class Silence final {
public:
	Silence() {
		SecKeychainGetUserInteractionAllowed(&_before);
		SecKeychainSetUserInteractionAllowed(false);
	}
	~Silence() {
		SecKeychainSetUserInteractionAllowed(_before);
	}

private:
	Boolean _before = true;

};

// Trial copies never come near the person’s own keychain. They get one of their own or none.
bool usable(NSMutableDictionary *query, bool adding) {
#ifdef SZCHAT_LOCAL_ONLY
	const auto path = qgetenv("SZCHAT_TEST_KEYCHAIN");
	SecKeychainRef chain = nullptr;
	if (path.isEmpty() || SecKeychainOpen(path.constData(), &chain) != errSecSuccess) return false;
	const id kept = CFBridgingRelease(chain);
	if (adding) query[(__bridge id)kSecUseKeychain] = kept;
	else query[(__bridge id)kSecMatchSearchList] = @[ kept ];
	return true;
#else
	return qgetenv("SZFRIENDS_KEY_STORE") != "file";
#endif
}

NSMutableDictionary *item(const QString &owner, NSString *service = kService) {
	return [@{
		(__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
		(__bridge id)kSecAttrService: service,
		(__bridge id)kSecAttrAccount: owner.toNSString(),
		(__bridge id)kSecAttrSynchronizable: @NO,
	} mutableCopy];
}

Result result(OSStatus status) {
	return status == errSecSuccess ? Result::Done : status == errSecItemNotFound ? Result::Missing : Result::Closed;
}

}

bool kept() {
	return true;
}

Result read(const QString &owner, QString *secret) {
	const auto silence = Silence();
	const auto query = item(owner);
	if (owner.isEmpty() || !usable(query, false)) return Result::Closed;
	query[(__bridge id)kSecReturnData] = @YES;
	CFTypeRef found = nullptr;
	const auto status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &found);
	NSData *data = CFBridgingRelease(found);
	if (status == errSecSuccess) *secret = QString::fromUtf8(QByteArray::fromNSData(data));
	return result(status);
}

Result forget(const QString &owner) {
	const auto silence = Silence();
	const auto query = item(owner);
	if (owner.isEmpty() || !usable(query, false)) return Result::Closed;
	return result(SecItemDelete((__bridge CFDictionaryRef)query));
}

Result write(const QString &owner, const QString &secret) {
	if (forget(owner) == Result::Closed) return Result::Closed;
	const auto silence = Silence();
	const auto query = item(owner);
	if (!usable(query, true)) return Result::Closed;
	query[(__bridge id)kSecAttrLabel] = @"SZ Chat: OpenRouter key for translation";
	query[(__bridge id)kSecValueData] = secret.toUtf8().toNSData();
	return result(SecItemAdd((__bridge CFDictionaryRef)query, nullptr));
}

namespace {

constexpr auto kKey = 32;
constexpr auto kStart = kCCBlockSizeAES128;
constexpr auto kSum = CC_SHA256_DIGEST_LENGTH;

// Two keys in one: the first locks the file, the second shows that nobody changed it.
Result fileKeys(const QString &owner, bool make, QByteArray *keys) {
	const auto silence = Silence();
	const auto query = item(owner, kFiles);
	if (owner.isEmpty() || !usable(query, false)) return Result::Closed;
	query[(__bridge id)kSecReturnData] = @YES;
	CFTypeRef found = nullptr;
	const auto state = result(SecItemCopyMatching((__bridge CFDictionaryRef)query, &found));
	NSData *data = CFBridgingRelease(found);
	if (state == Result::Done && data.length == 2 * kKey) {
		*keys = QByteArray::fromNSData(data);
		return state;
	}
	if (state != Result::Missing || !make) return state == Result::Done ? Result::Missing : state;
	auto fresh = QByteArray(2 * kKey, 0);
	if (SecRandomCopyBytes(kSecRandomDefault, fresh.size(), fresh.data()) != errSecSuccess) return Result::Closed;
	const auto added = item(owner, kFiles);
	if (!usable(added, true)) return Result::Closed;
	added[(__bridge id)kSecAttrLabel] = @"SZ Chat: assistant conversations";
	added[(__bridge id)kSecValueData] = fresh.toNSData();
	if (SecItemAdd((__bridge CFDictionaryRef)added, nullptr) != errSecSuccess) return Result::Closed;
	*keys = fresh;
	return Result::Done;
}

QByteArray sum(const QByteArray &keys, const QByteArray &data) {
	auto mark = QByteArray(kSum, 0);
	CCHmac(kCCHmacAlgSHA256, keys.constData() + kKey, kKey, data.constData(), data.size(), mark.data());
	return mark;
}

bool crypt(CCOperation way, const QByteArray &keys, const QByteArray &start, const QByteArray &from, QByteArray *to) {
	auto size = size_t(0);
	to->resize(from.size() + kCCBlockSizeAES128);
	const auto done = CCCrypt(way, kCCAlgorithmAES, kCCOptionPKCS7Padding, keys.constData(), kKey, start.constData(),
		from.constData(), from.size(), to->data(), to->size(), &size);
	to->resize(done == kCCSuccess ? qsizetype(size) : 0);
	return done == kCCSuccess;
}

}

Result seal(const QString &owner, const QByteArray &plain, QByteArray *sealed) {
	auto keys = QByteArray(), body = QByteArray();
	const auto state = fileKeys(owner, true, &keys);
	if (state != Result::Done) return state;
	auto start = QByteArray(kStart, 0);
	if (SecRandomCopyBytes(kSecRandomDefault, start.size(), start.data()) != errSecSuccess
		|| !crypt(kCCEncrypt, keys, start, plain, &body)) return Result::Closed;
	*sealed = start + body;
	*sealed += sum(keys, *sealed);
	return Result::Done;
}

Result unseal(const QString &owner, const QByteArray &sealed, QByteArray *plain) {
	auto keys = QByteArray();
	const auto state = fileKeys(owner, false, &keys);
	if (state != Result::Done) return state;
	const auto body = sealed.chopped(std::min<qsizetype>(kSum, sealed.size()));
	const auto mark = sum(keys, body);
	if (sealed.size() < kStart + kSum || timingsafe_bcmp(mark.constData(), sealed.constData() + body.size(), kSum)) return Result::Missing;
	return crypt(kCCDecrypt, keys, body.left(kStart), body.mid(kStart), plain) ? Result::Done : Result::Missing;
}

}
