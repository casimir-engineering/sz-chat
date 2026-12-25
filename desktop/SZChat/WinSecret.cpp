#include "ChatSecret.h"
#include "DesktopPch.h"

#include <windows.h>
#include <wincred.h>
#include <dpapi.h>

namespace ChatSecret {
namespace {

// Trial copies never come near what the person has saved.
bool usable() {
#ifdef SZCHAT_LOCAL_ONLY
	return false;
#else
	return qgetenv("SZFRIENDS_KEY_STORE") != "file";
#endif
}

std::wstring target(const QString &owner) {
	return (u"SZ Chat: OpenRouter key for translation/"_q + owner).toStdWString();
}

Result result(bool done) {
	return done ? Result::Done : GetLastError() == ERROR_NOT_FOUND ? Result::Missing : Result::Closed;
}

}

bool kept() {
	return true;
}

Result read(const QString &owner, QString *secret) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	PCREDENTIALW found = nullptr;
	const auto status = result(CredReadW(target(owner).c_str(), CRED_TYPE_GENERIC, 0, &found));
	if (status != Result::Done) return status;
	*secret = QString::fromUtf8(reinterpret_cast<const char*>(found->CredentialBlob), found->CredentialBlobSize);
	SecureZeroMemory(found->CredentialBlob, found->CredentialBlobSize);
	CredFree(found);
	return status;
}

Result write(const QString &owner, const QString &secret) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	auto name = target(owner);
	auto user = std::wstring(L"SZ Chat");
	auto bytes = secret.toUtf8();
	auto entry = CREDENTIALW();
	entry.Type = CRED_TYPE_GENERIC;
	entry.TargetName = name.data();
	entry.UserName = user.data();
	entry.CredentialBlob = reinterpret_cast<BYTE*>(bytes.data());
	entry.CredentialBlobSize = DWORD(bytes.size());
	entry.Persist = CRED_PERSIST_LOCAL_MACHINE; // Not carried to the person's other computers.
	return result(CredWriteW(&entry, 0));
}

Result forget(const QString &owner) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	return result(CredDeleteW(target(owner).c_str(), CRED_TYPE_GENERIC, 0));
}

namespace {

Result guard(const QString &owner, const QByteArray &from, QByteArray *to, bool lock) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	if (!lock && from.isEmpty()) return Result::Missing;
	auto name = owner.toUtf8();
	auto extra = DATA_BLOB{ DWORD(name.size()), reinterpret_cast<BYTE*>(name.data()) };
	auto in = DATA_BLOB{ DWORD(from.size()), reinterpret_cast<BYTE*>(const_cast<char*>(from.constData())) };
	auto out = DATA_BLOB();
	const auto done = lock ? CryptProtectData(&in, nullptr, &extra, nullptr, nullptr, CRYPTPROTECT_UI_FORBIDDEN, &out)
		: CryptUnprotectData(&in, nullptr, &extra, nullptr, nullptr, CRYPTPROTECT_UI_FORBIDDEN, &out);
	if (!done) {
		// Damaged, or from another Windows account: never again. Anything else may pass.
		const auto why = GetLastError();
		return !lock && (why == ERROR_INVALID_DATA || why == DWORD(NTE_BAD_KEY_STATE)) ? Result::Missing : Result::Closed;
	}
	*to = QByteArray(reinterpret_cast<const char*>(out.pbData), out.cbData);
	SecureZeroMemory(out.pbData, out.cbData);
	LocalFree(out.pbData);
	return Result::Done;
}

}

Result seal(const QString &owner, const QByteArray &plain, QByteArray *sealed) {
	return guard(owner, plain, sealed, true);
}

Result unseal(const QString &owner, const QByteArray &sealed, QByteArray *plain) {
	return guard(owner, sealed, plain, false);
}

}
