#include "ChatSecret.h"

#import <Foundation/Foundation.h>
#import <Security/Security.h>

#pragma clang diagnostic ignored "-Wdeprecated-declarations"

namespace ChatSecret {
namespace {

#ifdef SZCHAT_LOCAL_ONLY
NSString *const kService = @"app.shenzhen.szchat.local.translation";
#else
NSString *const kService = @"app.shenzhen.szchat.translation";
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

NSMutableDictionary *item(const QString &owner) {
	return [@{
		(__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
		(__bridge id)kSecAttrService: kService,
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

}
