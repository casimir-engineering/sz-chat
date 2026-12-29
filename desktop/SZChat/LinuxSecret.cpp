// Secrets in the desktop's own store (Secret Service: GNOME Keyring, KDE Wallet and others). Where there is none, in a
// file that only this user can read, as the profile itself is.
#include "ChatSecret.h"
#include "DesktopPch.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QHash>
#include <QtCore/QSaveFile>
#include <QtCore/QStandardPaths>
#include <QtDBus/QDBusArgument>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusMetaType>
#include <QtDBus/QDBusObjectPath>
#include <QtDBus/QDBusVariant>

#include <openssl/evp.h>
#include <openssl/rand.h>

#include <memory>

struct StoredSecret {
	QDBusObjectPath session;
	QByteArray parameters, value;
	QString type;
};
Q_DECLARE_METATYPE(StoredSecret)

QDBusArgument &operator<<(QDBusArgument &to, const StoredSecret &one) {
	to.beginStructure();
	to << one.session << one.parameters << one.value << one.type;
	to.endStructure();
	return to;
}

const QDBusArgument &operator>>(const QDBusArgument &from, StoredSecret &one) {
	from.beginStructure();
	from >> one.session >> one.parameters >> one.value >> one.type;
	from.endStructure();
	return from;
}

using Words = QMap<QString, QString>;

namespace ChatSecret {
namespace {

const auto kSecrets = u"org.freedesktop.Secret."_q;
const auto kRoot = u"/org/freedesktop/secrets"_q;

// Trial copies never come near what the person has saved.
bool usable() {
#ifdef SZCHAT_LOCAL_ONLY
	return false;
#else
	return qgetenv("SZFRIENDS_KEY_STORE") != "file";
#endif
}

enum class Found { Yes, No, Shut, NoStore };

class Store {
public:
	Store() {
		qDBusRegisterMetaType<StoredSecret>();
		qDBusRegisterMetaType<Words>();
	}

	Found read(const QString &kind, const QString &owner, QByteArray *value) {
		auto items = QList<QDBusObjectPath>();
		if (const auto state = find(kind, owner, &items); state != Found::Yes) return state;
		const auto answer = call(items.front().path(), u"Item"_q, u"GetSecret"_q, { QVariant::fromValue(_session) });
		if (!good(answer)) return Found::Shut;
		*value = qdbus_cast<StoredSecret>(answer.arguments().front()).value;
		return Found::Yes;
	}

	Found write(const QString &kind, const QString &owner, const QByteArray &value) {
		if (!open()) return Found::NoStore;
		const auto alias = call(kRoot, u"Service"_q, u"ReadAlias"_q, { u"default"_q });
		if (!good(alias)) return Found::NoStore;
		const auto place = alias.arguments().front().value<QDBusObjectPath>();
		// Making one would ask the person for a new password.
		if (place.path() == u"/") return Found::NoStore;
		const auto shut = ask(place.path(), u"Collection"_q);
		if (!good(shut) || shut.arguments().front().value<QDBusVariant>().variant().toBool()) return Found::Shut;
		const auto about = QVariantMap{
			{ kSecrets + u"Item.Label"_q, u"SZ Chat"_q },
			{ kSecrets + u"Item.Attributes"_q, QVariant::fromValue(names(kind, owner)) },
		};
		const auto made = call(place.path(), u"Collection"_q, u"CreateItem"_q, { about,
			QVariant::fromValue(StoredSecret{ _session, {}, value, u"application/octet-stream"_q }), true });
		return good(made) && made.arguments().front().value<QDBusObjectPath>().path() != u"/" ? Found::Yes : Found::Shut;
	}

	Found forget(const QString &kind, const QString &owner) {
		auto items = QList<QDBusObjectPath>();
		if (const auto state = find(kind, owner, &items); state != Found::Yes) return state;
		for (const auto &item : items) if (!good(call(item.path(), u"Item"_q, u"Delete"_q, {}))) return Found::Shut;
		return Found::Yes;
	}

private:
	static Words names(const QString &kind, const QString &owner) {
		return { { u"xdg:schema"_q, u"app.shenzhen.szchat"_q }, { u"kind"_q, kind }, { u"owner"_q, owner } };
	}
	static bool good(const QDBusMessage &answer) {
		return answer.type() == QDBusMessage::ReplyMessage && !answer.arguments().isEmpty();
	}
	QDBusMessage call(const QString &path, const QString &part, const QString &name, const QVariantList &with) {
		auto message = QDBusMessage::createMethodCall(u"org.freedesktop.secrets"_q, path, kSecrets + part, name);
		message.setArguments(with);
		return QDBusConnection::sessionBus().call(message, QDBus::Block, 4000);
	}
	QDBusMessage ask(const QString &path, const QString &part) {
		auto message = QDBusMessage::createMethodCall(u"org.freedesktop.secrets"_q, path,
			u"org.freedesktop.DBus.Properties"_q, u"Get"_q);
		message.setArguments({ kSecrets + part, u"Locked"_q });
		return QDBusConnection::sessionBus().call(message, QDBus::Block, 4000);
	}

	// Again each time: the store may have been started again since.
	bool open() {
		const auto answer = call(kRoot, u"Service"_q, u"OpenSession"_q, { u"plain"_q, QVariant::fromValue(QDBusVariant(QString())) });
		if (!good(answer) || answer.arguments().size() < 2) return false;
		_session = answer.arguments()[1].value<QDBusObjectPath>();
		return true;
	}

	Found find(const QString &kind, const QString &owner, QList<QDBusObjectPath> *items) {
		if (!open()) return Found::NoStore;
		const auto answer = call(kRoot, u"Service"_q, u"SearchItems"_q, { QVariant::fromValue(names(kind, owner)) });
		if (!good(answer) || answer.arguments().size() < 2) return Found::NoStore;
		*items = qdbus_cast<QList<QDBusObjectPath>>(answer.arguments()[0]);
		if (!items->isEmpty()) return Found::Yes;
		return qdbus_cast<QList<QDBusObjectPath>>(answer.arguments()[1]).isEmpty() ? Found::No : Found::Shut;
	}

	QDBusObjectPath _session;

};

Store &store() {
	static auto result = Store();
	return result;
}

QString place(const QString &kind, const QString &owner) {
	const auto name = QCryptographicHash::hash((kind + u'/' + owner).toUtf8(), QCryptographicHash::Sha256).toHex().left(32);
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + u"/SZChat/Secrets/"_q + QString::fromLatin1(name);
}

bool readFile(const QString &kind, const QString &owner, QByteArray *value) {
	auto file = QFile(place(kind, owner));
	if (!file.open(QIODevice::ReadOnly)) return false;
	*value = file.readAll();
	return !value->isEmpty();
}

bool writeFile(const QString &kind, const QString &owner, const QByteArray &value) {
	const auto path = place(kind, owner);
	const auto folder = QFileInfo(path).path();
	constexpr auto own = QFile::ReadOwner | QFile::WriteOwner;
	// The folder around it is the profile's too, which only opens when nobody else can look inside.
	if (!QDir().mkpath(folder) || !QFile::setPermissions(QFileInfo(folder).path(), own | QFile::ExeOwner)
		|| !QFile::setPermissions(folder, own | QFile::ExeOwner)) return false;
	auto file = QSaveFile(path);
	return file.open(QIODevice::WriteOnly) && file.setPermissions(own) && file.write(value) == value.size() && file.commit();
}

Result put(const QString &kind, const QString &owner, const QByteArray &value) {
	const auto state = store().write(kind, owner, value);
	if (state == Found::Yes) {
		QFile::remove(place(kind, owner));
		return Result::Done;
	}
	return state == Found::NoStore && writeFile(kind, owner, value) ? Result::Done : Result::Closed;
}

const auto kKey = u"translation key"_q;
const auto kSeal = u"file key"_q;
constexpr auto kSign = 8, kStart = 12, kTag = 16;

QByteArray sign(const QByteArray &key) {
	return QCryptographicHash::hash("SZ Chat file key" + key, QCryptographicHash::Sha256).left(kSign);
}

// AES-256 in GCM. `tag` is made when locking, and checked otherwise.
bool turn(bool lock, const QByteArray &key, const QByteArray &start, const QByteArray &extra, const QByteArray &from, QByteArray *to, QByteArray *tag) {
	const auto work = std::unique_ptr<EVP_CIPHER_CTX, decltype(&EVP_CIPHER_CTX_free)>(EVP_CIPHER_CTX_new(), EVP_CIPHER_CTX_free);
	const auto bytes = [](const QByteArray &one) { return reinterpret_cast<const unsigned char*>(one.constData()); };
	auto count = 0, last = 0;
	to->resize(from.size() + 16);
	const auto out = reinterpret_cast<unsigned char*>(to->data());
	if (!work || EVP_CipherInit_ex(work.get(), EVP_aes_256_gcm(), nullptr, bytes(key), bytes(start), lock) != 1
		|| EVP_CipherUpdate(work.get(), nullptr, &count, bytes(extra), int(extra.size())) != 1
		|| EVP_CipherUpdate(work.get(), out, &count, bytes(from), int(from.size())) != 1
		|| (!lock && EVP_CIPHER_CTX_ctrl(work.get(), EVP_CTRL_GCM_SET_TAG, kTag, tag->data()) != 1)
		|| EVP_CipherFinal_ex(work.get(), out + count, &last) != 1) return false;
	to->resize(count + last);
	if (!lock) return true;
	tag->resize(kTag);
	return EVP_CIPHER_CTX_ctrl(work.get(), EVP_CTRL_GCM_GET_TAG, kTag, tag->data()) == 1;
}

QHash<QString, QByteArray> Keys; // Those in use, by owner.

}

bool kept() {
	return true;
}

Result read(const QString &owner, QString *secret) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	auto value = QByteArray();
	const auto state = store().read(kKey, owner, &value);
	if (state != Found::Yes && !readFile(kKey, owner, &value)) return state == Found::No ? Result::Missing : Result::Closed;
	*secret = QString::fromUtf8(value);
	return Result::Done;
}

Result write(const QString &owner, const QString &secret) {
	return owner.isEmpty() || !usable() ? Result::Closed : put(kKey, owner, secret.toUtf8());
}

Result forget(const QString &owner) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	const auto state = store().forget(kKey, owner);
	if (state == Found::Shut) return Result::Closed;
	const auto file = QFile::remove(place(kKey, owner));
	return state == Found::Yes || file ? Result::Done : Result::Missing;
}

Result seal(const QString &owner, const QByteArray &plain, QByteArray *sealed) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	auto key = Keys.value(owner);
	if (key.isEmpty()) {
		const auto state = store().read(kSeal, owner, &key);
		if (state != Found::Yes && !readFile(kSeal, owner, &key)) {
			if (state == Found::Shut) return Result::Closed;
			key = QByteArray(32, '\0');
			if (RAND_bytes(reinterpret_cast<unsigned char*>(key.data()), 32) != 1) return Result::Closed;
			if (const auto done = put(kSeal, owner, key); done != Result::Done) return done;
		}
		if (key.size() != 32) return Result::Closed;
		Keys.insert(owner, key);
	}
	auto start = QByteArray(kStart, '\0'), locked = QByteArray(), tag = QByteArray();
	if (RAND_bytes(reinterpret_cast<unsigned char*>(start.data()), kStart) != 1
		|| !turn(true, key, start, owner.toUtf8(), plain, &locked, &tag)) return Result::Closed;
	*sealed = sign(key) + start + tag + locked;
	return Result::Done;
}

Result unseal(const QString &owner, const QByteArray &sealed, QByteArray *plain) {
	if (owner.isEmpty() || !usable()) return Result::Closed;
	if (sealed.size() < kSign + kStart + kTag) return Result::Missing;
	// The desktop’s store may be there today and not yesterday, so both places count.
	auto key = Keys.value(owner);
	const auto fits = [&] { return key.size() == 32 && sealed.startsWith(sign(key)); };
	if (!fits()) {
		const auto state = store().read(kSeal, owner, &key);
		if (!fits()) {
			key.clear();
			readFile(kSeal, owner, &key);
			if (!fits()) return state == Found::Yes || state == Found::No ? Result::Missing : Result::Closed;
		}
		if (!Keys.contains(owner)) Keys.insert(owner, key);
	}
	auto tag = sealed.mid(kSign + kStart, kTag);
	return turn(false, key, sealed.mid(kSign, kStart), owner.toUtf8(), sealed.mid(kSign + kStart + kTag), plain, &tag)
		? Result::Done : Result::Missing;
}

}
