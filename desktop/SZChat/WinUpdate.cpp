// Updates on Windows, by the rules of updates/README.md: the signed feed from GitHub first, then its two mirrors, once
// a day. Nothing is installed before the person agrees. The counterpart of MacUpdate.swift and MacUpdateFeed.swift.
#include "MacUpdate.h"
#include "DesktopPch.h"
#include "UpdateDifference.h"
#include "WinUpdatePieces.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDateTime>
#include <QtCore/QDir>
#include <QtCore/QEventLoop>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QJsonObject>
#include <QtCore/QPointer>
#include <QtCore/QRegularExpression>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtCore/QThread>
#include <QtCore/QTimer>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkCookie>
#include <QtNetwork/QNetworkCookieJar>
#include <QtNetwork/QNetworkProxyFactory>
#include <QtNetwork/QNetworkReply>
#include <QtWidgets/QApplication>
#include <QtWidgets/QPushButton>

#ifdef Q_OS_WIN
#include <windows.h>
#include <bcrypt.h>
#else
#include "LinuxUpdate.h"
#endif

#include <atomic>
#include <limits>
#include <optional>

namespace {

constexpr auto kManifestMax = 16 * 1024;
constexpr auto kPackageMax = qint64(256) * 1024 * 1024;
constexpr auto kPart = qint64(4) * 1024 * 1024;
constexpr auto kDay = 24 * 3600;

#ifdef SZCHAT_UPDATE_TEST_BASE
const auto kBase = QUrl(QStringLiteral(SZCHAT_UPDATE_TEST_BASE));
#else
const auto kBase = QUrl(u"https://github.com/casimir-engineering/sz-chat/releases/latest/download/"_q);
#endif
#ifdef SZCHAT_UPDATE_TEST_KEY
constexpr auto kKey = SZCHAT_UPDATE_TEST_KEY;
#else
constexpr auto kKey = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEw6/tX30nugT2QETh/Yifwnl21pIq8ots/CIJ135mHIR0J9jir6B1Ud4p3UdeNk9yKJKCLh2iLnAvJ7aVxa6sSw==";
#endif
#ifndef SZCHAT_UPDATE_PLATFORM
#define SZCHAT_UPDATE_PLATFORM "windows-x64"
#define SZCHAT_UPDATE_EXTENSION ".exe"
#endif
const auto kPlatform = QStringLiteral(SZCHAT_UPDATE_PLATFORM);
const auto kAsset = QStringLiteral("SZChat-" SZCHAT_UPDATE_PLATFORM);
const auto kExtension = QStringLiteral(SZCHAT_UPDATE_EXTENSION);
const auto kRepository = u"/casimir-engineering/sz-chat/releases/download/"_q;

// Release mirrors from the signed Friends host list v4. Never a host, redirect, path or version from a peer.
QList<QUrl> mirrors() {
#ifdef SZCHAT_UPDATE_TEST_BASE
	return { QUrl(u"http://127.0.0.1:8472/"_q), QUrl(u"http://127.0.0.1:8473/"_q) };
#else
	return { QUrl(u"https://friends.meerkat.orgabots.com/sz-chat/"_q), QUrl(u"https://friends-iroh.numberslabs.com/sz-chat/"_q) };
#endif
}

enum class Failure { None, Unavailable, Invalid, Storage };

// What changed since this build, and the installer it leads to. That one is not packed, so it isn't the published one.
struct Change {
	qint64 size = 0;
	QByteArray sha256;
	UpdateDifference leads;
};

struct Release {
	int build = 0;
	qint64 size = 0;
	QByteArray sha256;
	QString notes;
	std::optional<Change> change;
};

struct Answer {
	Failure failure = Failure::Unavailable;
	int status = 0;
	QByteArray body;
	QByteArray range;
};

// The two numbers of a signature, each 32 bytes, out of their DER envelope.
QByteArray plainSignature(const QByteArray &der) {
	const auto at = [&](qsizetype i) { return i < der.size() ? quint8(der[i]) : 0; };
	if (der.size() < 8 || der.size() > 72 || at(0) != 0x30 || at(1) != der.size() - 2) return {};
	auto result = QByteArray();
	auto position = qsizetype(2);
	for (auto i = 0; i != 2; ++i) {
		const auto size = qsizetype(at(position + 1));
		if (at(position) != 2 || !size || size > 33 || position + 2 + size > der.size()) return {};
		auto number = der.mid(position + 2, size);
		if (quint8(number[0]) & 0x80) return {};
		if (number.size() > 1 && !number[0]) {
			if (!(quint8(number[1]) & 0x80)) return {};
			number.remove(0, 1);
		}
		if (number.size() > 32) return {};
		result += QByteArray(32 - number.size(), '\0') + number;
		position += 2 + size;
	}
	return position == der.size() ? result : QByteArray();
}

#ifdef Q_OS_WIN
// ECDSA on P-256 with SHA-256, checked by Windows.
bool signedBy(const QByteArray &payload, const QByteArray &der, const QByteArray &publicKey) {
	const auto signature = plainSignature(der);
	static const auto start = QByteArray::fromHex("3059301306072a8648ce3d020106082a8648ce3d03010703420004");
	if (signature.isEmpty() || !publicKey.startsWith(start) || publicKey.size() != start.size() + 64) return false;
	const auto head = BCRYPT_ECCKEY_BLOB{ BCRYPT_ECDSA_PUBLIC_P256_MAGIC, 32 };
	auto blob = QByteArray(reinterpret_cast<const char*>(&head), sizeof(head)) + publicKey.mid(start.size());
	auto hash = QCryptographicHash::hash(payload, QCryptographicHash::Sha256);
	auto algorithm = BCRYPT_ALG_HANDLE();
	auto key = BCRYPT_KEY_HANDLE();
	if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_ECDSA_P256_ALGORITHM, nullptr, 0)) return false;
	const auto good = !BCryptImportKeyPair(algorithm, nullptr, BCRYPT_ECCPUBLIC_BLOB, &key,
			reinterpret_cast<PUCHAR>(blob.data()), ULONG(blob.size()), 0)
		&& !BCryptVerifySignature(key, nullptr, reinterpret_cast<PUCHAR>(hash.data()), ULONG(hash.size()),
			reinterpret_cast<PUCHAR>(const_cast<char*>(signature.data())), ULONG(signature.size()), 0);
	if (key) BCryptDestroyKey(key);
	BCryptCloseAlgorithmProvider(algorithm, 0);
	return good;
}
#else
using LinuxUpdate::signedBy;
#endif

// Only a shortcut: whatever is wrong with it, the whole package is still there.
std::optional<Change> changeIn(const QJsonObject &fields, qint64 most) {
	const auto digest = [](const QJsonValue &value) {
		static const auto valid = QRegularExpression(u"^[0-9a-f]{64}\\z"_q);
		return valid.match(value.toString()).hasMatch() ? value.toString().toLatin1() : QByteArray();
	};
	const auto target = fields[u"target"].toObject();
	for (const auto &item : fields[u"deltas"].toArray()) {
		const auto delta = item.toObject();
		if (delta[u"format"].toString() != u"zstd-patch-1" || delta[u"from"].toInteger() != SZCHAT_BUILD) continue;
		auto result = Change{ delta[u"size"].toInteger(), digest(delta[u"sha256"]) };
		result.leads.from = digest(delta[u"from_sha256"]);
		result.leads.size = target[u"size"].toInteger();
		result.leads.sha256 = digest(target[u"sha256"]);
		if (result.size < 1 || result.size >= most || result.sha256.isEmpty() || result.leads.from.isEmpty()
			|| result.leads.size < 1 || result.leads.sha256.isEmpty()) return {};
		return result;
	}
	return {};
}

std::optional<Release> verified(const QByteArray &data) {
	const auto strict = [](const QJsonValue &value) {
		const auto result = QByteArray::fromBase64Encoding(value.toString().toLatin1(), QByteArray::AbortOnBase64DecodingErrors);
		return result ? *result : QByteArray();
	};
	if (data.size() > kManifestMax) return {};
	const auto envelope = QJsonDocument::fromJson(data).object();
	const auto payload = strict(envelope[u"payload"]);
	if (payload.isEmpty() || !signedBy(payload, strict(envelope[u"signature"]), QByteArray::fromBase64(kKey))) return {};
	const auto fields = QJsonDocument::fromJson(payload).object();
	const auto build = fields[u"build"].toInteger();
	const auto version = fields[u"version"].toString();
	auto result = Release{ int(build), fields[u"size"].toInteger(), fields[u"sha256"].toString().toLatin1(), fields[u"notes"].toString() };
	static const auto digest = QRegularExpression(u"^[0-9a-f]{64}\\z"_q);
	if (fields[u"schema"].toInteger() != 1 || fields[u"platform"].toString() != kPlatform
		|| build < 1 || build > std::numeric_limits<int>::max()
		|| fields[u"file"].toString() != QString::number(build) + kExtension
		|| result.size < 1 || result.size > kPackageMax
		|| !digest.match(QString::fromLatin1(result.sha256)).hasMatch()
		|| version.trimmed().isEmpty() || version.toUcs4().size() > 64 || result.notes.toUcs4().size() > 1000) return {};
	result.change = changeIn(fields, result.size);
	return result;
}

bool permitted(const QUrl &url, const QString &filename) {
	if (!url.isValid() || !url.userInfo().isEmpty() || url.hasFragment() || url.scheme() != u"https" || url.port(443) != 443) return false;
	const auto host = url.host().toLower();
	if (host == u"release-assets.githubusercontent.com" || host == u"objects.githubusercontent.com") return true;
	const auto path = url.path(QUrl::FullyEncoded);
	if (host != u"github.com" || !path.startsWith(kRepository) || url.hasQuery()) return false;
	static const auto tag = QRegularExpression(u"^[a-zA-Z0-9][a-zA-Z0-9._-]{0,95}\\z"_q);
	const auto tail = path.mid(kRepository.size()).split(u'/');
	return tail.size() == 2 && tail[1] == filename && tag.match(tail[0]).hasMatch();
}

QUrl folderOf(const QUrl &url) {
	return url.adjusted(QUrl::RemoveFilename | QUrl::RemoveQuery);
}

// Where a redirect of GitHub's goes, empty if it may not be followed: only to its release files, within one release.
QUrl followed(const QUrl &url, const QByteArray &location, const QString &filename, QUrl *pin) {
	const auto next = url.resolved(QUrl::fromEncoded(location, QUrl::StrictMode));
	if (!permitted(next, filename)) return {};
	if (next.host().toLower() == u"github.com") {
		if (pin && !pin->isEmpty() && *pin != folderOf(next)) return {};
		if (pin) *pin = folderOf(next);
	}
	return next;
}

QUrl mirrored(const QUrl &root, int build, const QString &name = kAsset + kExtension) {
	return root.resolved(QUrl(u"builds/%1/%2"_q.arg(build).arg(name)));
}

QString folder() {
	return QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + u"/updates"_q;
}

int current() {
	return SZCHAT_BUILD;
}

// Looks for an update and downloads it, away from the window.
class Fetch final : public QThread {
public:
	struct Outcome {
		Failure failure = Failure::Unavailable;
		Release release;
		QString file; // Checked, if this build is newer.
		QByteArray sha256; // Of that file.
	};
	Fetch(int minimum, std::function<void(QString, int)> tell) : _minimum(minimum), _tell(std::move(tell)) {}
	~Fetch() override {
		_stopped = true;
		wait();
	}
	Outcome outcome;

private:
	void run() override {
		auto network = QNetworkAccessManager();
		network.setRedirectPolicy(QNetworkRequest::ManualRedirectPolicy);
		network.setCookieJar(new NoCookies());
		_network = &network;
		auto source = QUrl();
		outcome.failure = latest(source);
		if (outcome.failure == Failure::None && outcome.release.build > current()) {
			_tell(u"downloading"_q, 0);
			outcome.failure = download(source);
		}
		_network = nullptr;
	}

	class NoCookies final : public QNetworkCookieJar {
		QList<QNetworkCookie> cookiesForUrl(const QUrl &) const override { return {}; }
		bool setCookiesFromUrl(const QList<QNetworkCookie> &, const QUrl &) override { return false; }
	};

	// One request. A redirect is followed only from GitHub.
	Answer get(QUrl url, bool mirror, const QString &filename, const QByteArray &range, qint64 most, QUrl *pin) {
		for (auto hop = 0; hop != 5; ++hop) {
			auto request = QNetworkRequest(url);
			request.setHeader(QNetworkRequest::UserAgentHeader, u"SZChat-Updater"_q);
			request.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
			request.setAttribute(QNetworkRequest::CacheSaveControlAttribute, false);
			request.setRawHeader("Accept-Encoding", "identity");
			if (!range.isEmpty()) request.setRawHeader("Range", range);
			request.setTransferTimeout(12000);
			const auto reply = std::unique_ptr<QNetworkReply>(_network->get(request));
			auto loop = QEventLoop();
			auto stopping = QTimer();
			auto body = QByteArray();
			auto large = false;
			const auto take = [&] {
				const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
				const auto part = reply->readAll();
				if (status >= 300) return;
				body += part;
				if (body.size() > most) {
					large = true;
					reply->abort();
				}
			};
			QObject::connect(reply.get(), &QNetworkReply::readyRead, &loop, take);
			QObject::connect(reply.get(), &QNetworkReply::finished, &loop, &QEventLoop::quit);
			QObject::connect(&stopping, &QTimer::timeout, &loop, [&] { if (_stopped) reply->abort(); });
			stopping.start(200);
			if (!reply->isFinished()) loop.exec();
			if (large) return { Failure::Invalid };
			const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
			if (_stopped || !status || reply->url() != url) return {};
			if (status == 301 || status == 302 || status == 303 || status == 307 || status == 308) {
				if (mirror) return {};
				url = followed(url, reply->rawHeader("Location"), filename, pin);
				if (url.isEmpty()) return { Failure::Invalid };
				continue;
			}
			if (reply->error() != QNetworkReply::NoError && status < 400) return {};
			take();
			return { Failure::None, status, body, reply->rawHeader("Content-Range") };
		}
		return { Failure::Invalid };
	}

	Failure latest(QUrl &source) {
		auto failure = Failure::Unavailable;
		const auto name = kAsset + u".json"_q;
		for (const auto &root : QList<QUrl>{ kBase } + mirrors()) {
			if (_stopped) return Failure::Unavailable;
			const auto mirror = root != kBase;
			auto pin = QUrl();
			const auto answer = get(root.resolved(QUrl(mirror ? u"latest/"_q + name : name)), mirror, name, {}, kManifestMax, &pin);
			if (answer.failure == Failure::Invalid) failure = Failure::Invalid;
			if (answer.failure != Failure::None || answer.status != 200) continue;
			const auto release = verified(answer.body);
			// An older release than one already seen is no answer: someone may be holding this computer back.
			if (!release || release->build < _minimum) {
				failure = Failure::Invalid;
				continue;
			}
			outcome.release = *release;
			source = mirror ? mirrored(root, release->build)
				: (pin.isEmpty() ? kBase : pin).resolved(QUrl(kAsset + kExtension));
			return Failure::None;
		}
		return failure;
	}

	Failure download(const QUrl &source) {
		using Pieces = WinUpdatePieces;
		auto places = QList<Pieces::Place>();
		for (const auto &root : mirrors()) {
			const auto place = mirrored(root, outcome.release.build);
			if (place == source) places.prepend({ place, true });
			else places.append({ place, true });
		}
		auto sources = places;
		if (!places.isEmpty() && places.front().url == source) {
			// GitHub's latest may be another version by now: that costs nothing here, a wrong answer only drops it.
			sources.append({ kBase.resolved(QUrl(kAsset + kExtension)), false });
		} else {
			places.prepend({ source, false });
			sources = places;
		}

		if (!QDir().mkpath(folder())) return Failure::Storage;
		const auto name = folder() + u'/' + QString::fromLatin1(outcome.release.sha256);
		for (const auto &old : QDir(folder()).entryInfoList(QDir::Files)) {
			const auto is = old.completeBaseName().toLatin1();
			const auto &change = outcome.release.change;
			if (is != outcome.release.sha256 && !(change && (is == change->sha256 || is == change->leads.sha256))) QFile::remove(old.filePath());
		}
		const auto whole = name + kExtension, part = name + u".part"_q, pieces = name + u".pieces"_q, list = name + u".list"_q;
		outcome.sha256 = outcome.release.sha256;
		if (checked(whole)) {
			outcome.file = whole;
			return Failure::None;
		}
		QFile::remove(whole);
		if (!QFileInfo(part).size() && !begun(list) && changed(source, name + u".tried"_q)) return Failure::None;
		if (_stopped) return Failure::Unavailable;
		if (!QFileInfo(part).size()) {
			const auto fetched = Pieces(_network, pieces, list, outcome.release.size).run(sources,
				[](const QUrl &url, const QByteArray &location, QUrl *pin) { return followed(url, location, kAsset + kExtension, pin); },
				[this] { return _stopped.load(); },
				[this](int percent) { _tell(u"downloading"_q, percent); });
			if (fetched == Pieces::Result::Unavailable) return Failure::Unavailable;
			if (fetched == Pieces::Result::Storage) return Failure::Storage;
			if (fetched == Pieces::Result::Whole) {
				if (checked(pieces)) {
					if (!QFile::rename(pieces, whole)) return Failure::Storage;
					QFile::remove(list);
					outcome.file = whole;
					return Failure::None;
				}
				QFile::remove(pieces);
				QFile::remove(list);
			}
		}
		// One source after the other: a wrong one cannot spoil what another gives, and none needs to give parts. Once
		// begun, this goes on the next time, so that it gets to its end on a slow connection too.
		auto failure = Failure::Unavailable;
		for (const auto &place : places) {
			if (_stopped) return Failure::Unavailable;
			const auto result = transfer(place.url, place.mirror, part, whole);
			if (result == Failure::None || result == Failure::Storage) return result;
			if (result == Failure::Invalid) failure = result;
		}
		return failure;
	}

	Failure transfer(const QUrl &source, bool mirror, const QString &path, const QString &whole) {
		const auto &release = outcome.release;
		auto part = QFile(path);
		if (!part.open(QIODevice::ReadWrite)) return Failure::Storage;
		if (part.size() > release.size) part.resize(0);
		auto offset = part.size();
		auto resumed = offset > 0;
		auto full = false;
		const auto restart = [&] {
			resumed = false;
			offset = 0;
			return part.resize(0);
		};
		while (!_stopped) {
			if (offset == release.size) {
				part.close();
				if (checked(part.fileName())) {
					if (!part.rename(whole)) return Failure::Storage;
					outcome.file = whole;
					return Failure::None;
				}
				if (!resumed) {
					part.remove();
					return Failure::Invalid;
				}
				// The beginning may have come from a blocked or broken source. This one gets a clean attempt.
				if (!part.open(QIODevice::ReadWrite) || !restart()) return Failure::Storage;
			}
			const auto end = std::min(offset + kPart, release.size) - 1;
			const auto range = full ? QByteArray()
				: "bytes=" + QByteArray::number(offset) + '-' + QByteArray::number(end);
			auto pin = source.host().toLower() == u"github.com" && source.path().startsWith(kRepository) ? folderOf(source) : QUrl();
			const auto answer = get(source, mirror, kAsset + kExtension, range, release.size, &pin);
			if (answer.failure != Failure::None) return answer.failure;
			if (answer.status == 200) {
				if (answer.body.size() != release.size) return Failure::Invalid;
				if (!restart()) return Failure::Storage;
			} else if (answer.status == 206 || answer.status == 416) {
				const auto expected = "bytes " + QByteArray::number(offset) + '-' + QByteArray::number(end)
					+ '/' + QByteArray::number(release.size);
				if (answer.status != 206 || answer.range != expected || answer.body.size() != end - offset + 1) {
					// A stale beginning, or a proxy that does not know ranges. Once more, whole.
					if (full) return Failure::Invalid;
					full = true;
					if (!restart()) return Failure::Storage;
					continue;
				}
			} else {
				return Failure::Unavailable;
			}
			if (!part.seek(offset) || part.write(answer.body) != answer.body.size() || !part.flush()) return Failure::Storage;
			offset += answer.body.size();
			_tell(u"downloading"_q, int(offset * 100 / release.size));
		}
		return Failure::Unavailable;
	}

	static bool begun(const QString &list) {
		auto file = QFile(list);
		return file.open(QIODevice::ReadOnly) && !file.readAll().replace('\0', "").isEmpty();
	}

	// The new installer from the installed files and what changed. False whenever that doesn't work: the whole package does.
	bool changed(const QUrl &source, const QString &tried) {
		const auto &change = outcome.release.change;
		if (!change) return false;
		const auto made = folder() + u'/' + QString::fromLatin1(change->leads.sha256) + kExtension;
		if (!checked(made, change->leads.size, change->leads.sha256)) {
			// Stays behind when this fails, or when the app doesn't live to the end of it: then not again for this version.
			if (QFile::exists(tried)) {
				QFile::remove(made);
				return false;
			}
			const auto name = kAsset + u"-from-%1.zst"_q.arg(current());
			auto places = QList<WinUpdatePieces::Place>();
			auto github = folderOf(source);
			for (const auto &root : mirrors()) {
				if (mirrored(root, outcome.release.build) == source) github = kBase;
				places.append({ mirrored(root, outcome.release.build, name), true });
			}
			places.prepend({ github.resolved(QUrl(name)), false });
			auto difference = change->leads;
			difference.file = folder() + u'/' + QString::fromLatin1(change->sha256) + u".pieces"_q;
			const auto list = folder() + u'/' + QString::fromLatin1(change->sha256) + u".list"_q;
			const auto fetched = WinUpdatePieces(_network, difference.file, list, change->size).run(places,
				[&](const QUrl &url, const QByteArray &location, QUrl *pin) { return followed(url, location, name, pin); },
				[this] { return _stopped.load(); },
				[this](int percent) { _tell(u"downloading"_q, percent); });
			if (fetched != WinUpdatePieces::Result::Whole) return false;
			const auto good = checked(difference.file, change->size, change->sha256);
			if (good) {
				if (!QFile(tried).open(QIODevice::WriteOnly)) return false;
				if (!RebuildUpdate(QCoreApplication::applicationDirPath(), difference, made, folder())) return false;
				QFile::remove(tried);
			}
			QFile::remove(difference.file);
			QFile::remove(list);
			if (!good) return false;
		}
		outcome.file = made;
		outcome.sha256 = change->leads.sha256;
		return true;
	}

	bool checked(const QString &path) const {
		return checked(path, outcome.release.size, outcome.release.sha256);
	}

	static bool checked(const QString &path, qint64 size, const QByteArray &sha256) {
		auto file = QFile(path);
		if (!file.open(QIODevice::ReadOnly) || file.size() != size) return false;
		auto hash = QCryptographicHash(QCryptographicHash::Sha256);
		return hash.addData(&file) && hash.result().toHex() == sha256;
	}

	const int _minimum;
	const std::function<void(QString, int)> _tell;
	QNetworkAccessManager *_network = nullptr;
	std::atomic<bool> _stopped = false;

};

class Updater final : public QObject {
public:
	using QObject::QObject;
	std::function<void(QString state, int value, QString notes)> changed;

	void start() {
		QNetworkProxyFactory::setUseSystemConfiguration(true);
		auto settings = QSettings();
		// Set just before the installer ran. Still this build: it could not finish.
		const auto wanted = settings.value(u"update/installing"_q).toInt();
		settings.remove(u"update/installing"_q);
		if (wanted > current()) {
			tell(u"unfinished"_q, current());
			_nextTry = QDateTime::currentSecsSinceEpoch() + 60;
		} else if (!due() && highest() == current()) {
			QDir(folder()).removeRecursively();
			tell(u"current"_q, current());
		}
		connect(&_timer, &QTimer::timeout, this, [this] { tick(); });
		_timer.start(60000);
		QTimer::singleShot(3000, this, [this] { tick(); });
	}

	void check() {
		if (_fetch || _approved) return;
		tell(u"checking"_q, current());
		_fetch = std::make_unique<Fetch>(highest(), [this](QString state, int value) {
			QMetaObject::invokeMethod(this, [=, this] { if (_fetch) tell(state, value); }, Qt::QueuedConnection);
		});
		connect(_fetch.get(), &QThread::finished, this, [this] { finished(); }, Qt::QueuedConnection);
		_fetch->start();
	}

	bool approve(int build) {
		if (_fetch || _ready.isEmpty() || _release.build != build) return false;
		_approved = true;
		return true;
	}

	void stop() {
		_timer.stop();
		changed = {};
		_fetch.reset();
	}

	// After the window and the helper are gone. The installer waits for this process, then opens SZ Chat again.
	void install() {
		if (!_approved) return;
#ifndef Q_OS_WIN
		LinuxUpdate::install(_ready, _sha256, _release.build);
#else
		// Held open, so nothing can replace the file between the check and the start.
		const auto path = QDir::toNativeSeparators(_ready);
		const auto file = CreateFileW(reinterpret_cast<const wchar_t*>(path.utf16()), GENERIC_READ, FILE_SHARE_READ,
			nullptr, OPEN_EXISTING, 0, nullptr);
		auto started = false;
		auto check = QFile(_ready);
		auto hash = QCryptographicHash(QCryptographicHash::Sha256);
		if (file != INVALID_HANDLE_VALUE && check.open(QIODevice::ReadOnly) && hash.addData(&check)
			&& hash.result().toHex() == _sha256) {
			check.close();
			auto settings = QSettings();
			settings.setValue(u"update/installing"_q, _release.build);
			settings.sync();
			started = run(path, u"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /UPDATE=1"_q);
		}
		if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
		if (!started) run(QDir::toNativeSeparators(QCoreApplication::applicationFilePath()), {});
#endif
	}

private:
#ifdef Q_OS_WIN
	static bool run(const QString &program, const QString &arguments) {
		auto line = (u"\"%1\" "_q.arg(program) + arguments).toStdWString();
		auto info = STARTUPINFOW();
		info.cb = sizeof(info);
		auto process = PROCESS_INFORMATION();
		if (!CreateProcessW(reinterpret_cast<const wchar_t*>(program.utf16()), line.data(), nullptr, nullptr, FALSE,
				0, nullptr, nullptr, &info, &process)) return false;
		CloseHandle(process.hThread);
		CloseHandle(process.hProcess);
		return true;
	}
#endif

	static int highest() {
		return std::max(current(), QSettings().value(u"update/highest"_q).toInt());
	}

	static bool due() {
		const auto last = QSettings().value(u"update/lastSuccess"_q).toLongLong();
		const auto now = QDateTime::currentSecsSinceEpoch();
		return !last || now < last || now - last >= kDay;
	}

	void tick() {
		if (QDateTime::currentSecsSinceEpoch() >= _nextTry && (due() || (highest() > current() && _ready.isEmpty()))) check();
	}

	void tell(const QString &state, int value) {
		if (changed) changed(state, value, _release.notes);
	}

	void finished() {
		if (!_fetch) return;
		const auto fetch = std::move(_fetch);
		const auto &result = fetch->outcome;
		auto settings = QSettings();
		if (result.release.build > highest()) {
			settings.setValue(u"update/highest"_q, result.release.build);
			_ready.clear();
		}
		if (result.failure == Failure::None) {
			_delay = 60;
			_nextTry = 0;
			settings.setValue(u"update/lastSuccess"_q, QDateTime::currentSecsSinceEpoch());
			if (result.release.build > current()) {
				_release = result.release;
				_ready = result.file;
				_sha256 = result.sha256;
			}
		} else {
			_nextTry = QDateTime::currentSecsSinceEpoch() + _delay;
			_delay = std::min(_delay * 2, qint64(3600));
		}
		if (!_ready.isEmpty()) tell(u"ready"_q, _release.build);
		else if (result.failure == Failure::None) tell(u"current"_q, current());
		else tell(result.failure == Failure::Invalid ? u"invalid"_q : result.failure == Failure::Storage ? u"unprepared"_q : u"failed"_q, current());
	}

	std::unique_ptr<Fetch> _fetch;
	QTimer _timer;
	Release _release;
	QString _ready;
	QByteArray _sha256;
	qint64 _nextTry = 0;
	qint64 _delay = 60;
	bool _approved = false;

};

Updater *Instance = nullptr;

}

void StartMacUpdates(
		QPushButton *button,
		std::function<bool(const QString &)> approve,
		std::function<void(const QString &)> notify) {
#ifndef Q_OS_WIN
	// Somebody else keeps this copy up to date.
	if (!LinuxUpdate::possible()) return button->hide();
#endif
	Instance = new Updater(qApp);
	const auto weak = QPointer<QPushButton>(button);
	const auto check = QObject::tr("Check for updates");
	button->setText(check);
	button->setAccessibleName(check);
	Instance->changed = [=](const QString &state, int value, const QString &notes) {
		if (!weak) return;
		const auto ready = state == u"ready";
		const auto busy = state == u"checking" || state == u"downloading";
		auto title = check;
		auto message = QString();
		if (state == u"checking") title = QObject::tr("Checking…");
		else if (state == u"downloading") title = QObject::tr("Downloading · %1%").arg(value);
		else if (state == u"current") title = QObject::tr("Up to date · %1").arg(value);
		else if (ready) {
			title = QObject::tr("Restart to update");
			message = QObject::tr("Build %1 is ready.").arg(value);
		} else {
			title = QObject::tr("Retry update");
			message = state == u"invalid" ? QObject::tr("Update verification failed.")
				: state == u"unfinished" ? QObject::tr("The update couldn’t be installed. You still have the version you had before.")
				: state == u"unprepared" ? QObject::tr("Couldn’t get the update ready to install. Check that this PC has free space, then try again.")
				: QObject::tr("Couldn’t check for or download an update. Check your internet connection, then try again.");
		}
		weak->setProperty("updateState", state);
		weak->setProperty("updateBuild", ready ? value : 0);
		weak->setProperty("updateNotes", notes);
		weak->setText(title);
		weak->setAccessibleName(title);
		weak->setToolTip(message.isEmpty() ? check : message);
		weak->setEnabled(!busy);
		if (ready || state == u"unfinished" || (!message.isEmpty() && weak->isVisible())) notify(message);
	};
	QObject::connect(button, &QPushButton::clicked, button, [=] {
		const auto build = button->property("updateBuild").toInt();
		if (!build) {
			Instance->check();
			return;
		}
		const auto notes = button->property("updateNotes").toString();
		const auto prompt = QObject::tr("Restart SZ Chat to install build %1?").arg(build)
			+ (notes.isEmpty() ? QString() : u"\n\n"_q + notes);
		if (approve(prompt) && Instance->approve(build)) QCoreApplication::quit();
	});
	QTimer::singleShot(0, button, [] { Instance->start(); });
}

void MacUpdateHint(int) {
}

void FinishMacUpdates() {
	if (!Instance) return;
	Instance->stop();
	Instance->install();
}
