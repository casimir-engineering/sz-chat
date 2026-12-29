#include "LinuxUpdate.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QCryptographicHash>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QProcess>
#include <QtCore/QSettings>

#include <openssl/evp.h>
#include <openssl/x509.h>

#include <memory>

using namespace Qt::StringLiterals;

namespace LinuxUpdate {
namespace {

QString own() {
	return qEnvironmentVariable("APPIMAGE");
}

}

bool signedBy(const QByteArray &payload, const QByteArray &signature, const QByteArray &publicKey) {
	static const auto start = QByteArray::fromHex("3059301306072a8648ce3d020106082a8648ce3d03010703420004");
	if (!publicKey.startsWith(start) || publicKey.size() != start.size() + 64) return false;
	auto at = reinterpret_cast<const unsigned char*>(publicKey.constData());
	const auto key = std::unique_ptr<EVP_PKEY, decltype(&EVP_PKEY_free)>(d2i_PUBKEY(nullptr, &at, long(publicKey.size())), EVP_PKEY_free);
	const auto work = std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)>(EVP_MD_CTX_new(), EVP_MD_CTX_free);
	return key && work && EVP_DigestVerifyInit(work.get(), nullptr, EVP_sha256(), nullptr, key.get()) == 1
		&& EVP_DigestVerify(work.get(), reinterpret_cast<const unsigned char*>(signature.constData()), size_t(signature.size()),
			reinterpret_cast<const unsigned char*>(payload.constData()), size_t(payload.size())) == 1;
}

bool possible() {
	return !own().isEmpty() && QFileInfo(own()).isFile();
}

void install(const QString &file, const QByteArray &sha256, int build) {
	// A link stays where it is. What it leads to is replaced.
	const auto place = QFileInfo(own()).canonicalFilePath();
	if (place.isEmpty()) return;
	const auto fresh = place + u".new"_s, before = place + u".before"_s;
	QFile::remove(fresh);
	const auto ready = [&] {
		// The copy is checked, so nothing can replace it between the check and the start.
		if (!QFile::copy(file, fresh)) return false;
		auto check = QFile(fresh);
		auto hash = QCryptographicHash(QCryptographicHash::Sha256);
		if (!check.open(QIODevice::ReadOnly) || !hash.addData(&check) || hash.result().toHex() != sha256) return false;
		check.close();
		if (!check.setPermissions(QFileInfo(place).permissions() | QFile::ReadOwner | QFile::WriteOwner | QFile::ExeOwner)) return false;
		auto settings = QSettings();
		settings.setValue(u"update/installing"_s, build);
		settings.sync();
		return true;
	}();
	if (!ready) QFile::remove(fresh);
	// The second start finds the note above and says that the update didn’t work.
	const auto script = uR"(
place=$1 fresh=$2 before=$3 old=$4
while kill -0 "$old" 2>/dev/null; do sleep 0.2; done
if [ -f "$fresh" ] && mv -f "$place" "$before"; then
	if mv -f "$fresh" "$place"; then
		"$place" & new=$!
		sleep 6
		if kill -0 $new 2>/dev/null || wait $new; then rm -f "$before"; exit 0; fi
	fi
	mv -f "$before" "$place"
fi
exec "$place"
)"_s;
	QProcess::startDetached(u"/bin/sh"_s, { u"-c"_s, script, u"szchat-update"_s, place, fresh, before,
		QString::number(QCoreApplication::applicationPid()) }, QFileInfo(place).path());
}

}
