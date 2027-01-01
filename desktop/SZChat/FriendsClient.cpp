#include "FriendsClient.h"
#include "ChatBitchat.h"

#ifdef SZCHAT_WINDOWS_BITCHAT
#include <QGuiApplication>
#endif
#include "ChatListener.h"
#include "ChatTranslator.h"

#include <QCoreApplication>
#include <QDeadlineTimer>
#include <QDir>
#include <QFileInfo>
#include <QHash>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLocalSocket>
#include <QLocale>
#include <QPointer>
#include <QProcess>
#include <QStandardPaths>
#include <QTimer>

#include <algorithm>

#ifdef Q_OS_UNIX
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>
#endif
#ifdef Q_OS_WIN
#include <windows.h>
#endif

namespace {

constexpr auto kFrameMax = 8 * 1024 * 1024;
constexpr auto kOutstandingMax = 128;

QString operator""_q(const char16_t *value, std::size_t size) {
	return QString::fromUtf16(value, qsizetype(size));
}

#ifdef Q_OS_UNIX
bool privateDirectory(const QString &path, bool create) {
	const auto name = QFile::encodeName(path);
	if (create && ::mkdir(name.constData(), 0700) && errno != EEXIST) {
		return false;
	}
	struct stat info;
	return !::lstat(name.constData(), &info)
		&& S_ISDIR(info.st_mode)
		&& info.st_uid == ::geteuid()
		&& !(info.st_mode & 0077);
}

bool trustedHelper(const QString &path) {
	struct stat info;
	return !::lstat(QFile::encodeName(path).constData(), &info)
		&& S_ISREG(info.st_mode)
		&& (info.st_uid == ::geteuid() || !info.st_uid)
		&& !(info.st_mode & 0022)
		&& QFileInfo(path).isExecutable();
}

bool ourChild(qintptr descriptor, qint64 pid) {
	if (pid <= 0 || descriptor < 0) {
		return false;
	}
#ifdef Q_OS_MAC
	uid_t user = 0;
	gid_t group = 0;
	pid_t peer = -1;
	auto size = socklen_t(sizeof(peer));
	return !::getpeereid(int(descriptor), &user, &group)
		&& user == ::geteuid()
		&& !::getsockopt(int(descriptor), SOL_LOCAL, LOCAL_PEERPID, &peer, &size)
		&& size == sizeof(peer)
		&& peer == pid;
#elif defined(SO_PEERCRED) && defined(__linux__)
	struct ucred peer;
	auto size = socklen_t(sizeof(peer));
	return !::getsockopt(int(descriptor), SOL_SOCKET, SO_PEERCRED, &peer, &size)
		&& size == sizeof(peer)
		&& peer.uid == ::geteuid()
		&& peer.pid == pid;
#else
	return false;
#endif
}

QString socketPath(const QString &profile) {
	const auto bytes = profile.toUtf8();
	const auto primary = profile + u"/ipc/helper.sock"_q;
	if (primary.toUtf8().size() < 104) {
		return primary;
	}
#ifdef Q_OS_MAC
	char directory[1024];
	const auto length = ::confstr(_CS_DARWIN_USER_TEMP_DIR, directory, sizeof(directory));
	if (!length || length > sizeof(directory)) {
		return {};
	}
	const auto temp = QString::fromUtf8(directory);
#else
	const auto runtime = qEnvironmentVariable("XDG_RUNTIME_DIR");
	const auto temp = runtime.startsWith('/') ? runtime : u"/tmp"_q;
#endif
	auto hash = quint64(0xcbf29ce484222325ULL);
	for (const auto byte : bytes) {
		hash = (hash ^ quint8(byte)) * 0x100000001b3ULL;
	}
	const auto path = QDir(temp).filePath(
		u"szfriends-%1/helper.sock"_q.arg(hash, 16, 16, QLatin1Char('0')));
	return (path.toUtf8().size() < 104) ? path : QString();
}
#endif

#ifdef Q_OS_WIN
// The helper writes the name of its pipe here once it listens (szfriends-helper, windows/ipc.rs).
// Only a local pipe with the prefix of our own names is ever opened.
QString pipeName(const QString &profile) {
	auto file = QFile(profile + u"/ipc/helper.pipe"_q);
	if (!file.open(QIODevice::ReadOnly)) {
		return {};
	}
	const auto name = QString::fromUtf8(file.read(512)).trimmed();
	const auto start = QStringLiteral("\\\\.\\pipe\\");
	return (name.startsWith(start) && !name.mid(start.size()).contains(u'\\')) ? name : QString();
}

bool ourChild(qintptr descriptor, qint64 pid) {
	auto server = ULONG();
	return pid > 0
		&& GetNamedPipeServerProcessId(reinterpret_cast<HANDLE>(descriptor), &server)
		&& qint64(server) == pid;
}
#endif

QJsonObject hello(bool calls) {
	auto caps = QJsonArray{ "drop.files", "list.menu", "nearby.found",
		"nearby.requests", "files.private", "files.again", "transfers.progress", "groups", "groups.search", "groups.files", "groups.members", "groups.mention", "mesh.relay",
		"feedback.v1", "chats.linked", "chats.channels", "translate.v1", "translate.v2", "translate.arrive", "needs_you", "link_state", "calls.history", "files.auto", "chats.captions" };
	if (kSharesPresence) {
		caps.append("chats.presence");
		caps.append("chats.seen");
	}
	if (ChatTranslator::offered()) caps.append("translate.device");
#ifdef Q_OS_WIN
	// Our own server translates where the system can’t.
	caps.append("translate.relay");
#endif
	if (ChatListener::offered()) caps.append("voice.text.v1");
#ifdef SZCHAT_MAC_BITCHAT
	caps.append(QString(ChatBitchat::kCapability));
#elif defined(SZCHAT_WINDOWS_BITCHAT)
	if (QGuiApplication::platformName() == QStringLiteral("windows")) {
		caps.append(QString(ChatBitchat::kCapability));
	}
#endif
#if defined(SZCHAT_MAC_UPDATES) || defined(SZCHAT_WIN_UPDATES)
	caps.append("szchat.updates");
	caps.append("szchat.notifications");
	caps.append("notifications.focus");
#endif
	caps.append("stickers");
	caps.append("compare");
	caps.append("contacts.add");
	caps.append("chat.tags");
	caps.append("chats.ai");
	caps.append("edit.confirm");
	if (calls) {
		caps.append("calls.direct");
		caps.append("calls.group");
		caps.append("calls.group.media");
	}
	// The language the person chose for this computer. QLocale() is only the one of dates and numbers.
	const auto spoken = QLocale::system().uiLanguages().value(0, QLocale().bcp47Name());
	const auto app = QCoreApplication::applicationVersion();
	return {
		{ "type", "hello" }, { "id", "0" },
		{ "protocol", QJsonObject{ { "major", 1 }, { "minor", 0 }, { "min_major", 1 } } },
		{ "client", QJsonObject{
			{ "app_id", "app.shenzhen.szchat" }, { "app_name", "SZ Chat" },
			{ "app_version", app.isEmpty() ? u"1.0"_q : app },
			{ "toolkit", "qt6" }, { "reveal_in", "Files" },
			{ "pid", QCoreApplication::applicationPid() },
		} },
		{ "embedded_helper", QJsonValue::Null },
		{ "capabilities", caps },
		{ "open_formats", QJsonArray{ "png", "jpg", "jpeg", "webp", "heic", "heif", "txt" } }, { "locale", spoken },
	};
}

}

struct FriendsClient::Session final : QObject {
	struct Request {
		QString view;
		bool cancelled = false;
		bool transferCancel = false;
	};
	struct View {
		QString token;
		QString name;
		qint64 revision = 0;
	};

	explicit Session(FriendsClient *owner) : owner(owner) {
		socket.setReadBufferSize(kFrameMax + 1);
		deadline.setSingleShot(true);
		connect(&deadline, &QTimer::timeout, this, [this] {
			fail(tr("SZ Chat is taking too long to start. It is trying again."));
		});
		connect(&process, &QProcess::started, this, &Session::poll);
		connect(&process, &QProcess::finished, this, [this] {
			fail(tr("SZ Chat had a problem. If it is open twice, quit the other copy."));
		});
		connect(&process, &QProcess::errorOccurred, this, [this] {
			fail(tr("SZ Chat could not start. If this keeps happening, install it again."));
		});
		connect(&socket, &QLocalSocket::connected, this, &Session::connected);
		connect(&socket, &QLocalSocket::readyRead, this, &Session::readFrames);
		connect(&socket, &QLocalSocket::disconnected, this, [this] {
			if (greeted) {
				fail(tr("SZ Chat had a problem. It is trying again."));
			}
		});
		connect(&socket, &QLocalSocket::errorOccurred, this, [this] {
			if (greeted) {
				fail(tr("SZ Chat had a problem. It is trying again."));
			}
		});
	}

	void launch() {
#ifdef Q_OS_UNIX
		const auto executable = QCoreApplication::applicationDirPath() + u"/szchat-helper"_q;
		if (!trustedHelper(executable)) {
			return fail(tr("Part of SZ Chat is missing. Please install it again."));
		}
		const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
#ifdef SZCHAT_LOCAL_ONLY
		const auto root = base + u"/SZChat-Local"_q;
#else
		const auto root = base + u"/SZChat"_q;
#endif
		const auto state = root + u"/Friends"_q;
		if (!QDir::isAbsolutePath(base) || !QDir().mkpath(base)
			|| !privateDirectory(root, true) || !privateDirectory(state, true)) {
			return fail(tr("Could not open a private SZ Chat profile."));
		}
		const auto canonical = QFileInfo(state).canonicalFilePath();
		address = socketPath(canonical);
		if (canonical.isEmpty() || address.isEmpty()) {
			return fail(tr("The SZ Chat profile path cannot be used."));
		}
		auto env = QProcessEnvironment::systemEnvironment();
		for (const auto &name : env.keys()) {
			if (name.startsWith("SZFRIENDS_") || name.startsWith("FRIENDS_")
				|| name.startsWith("DYLD_") || name.startsWith("LD_")) {
				env.remove(name);
			}
		}
		env.insert(u"SZFRIENDS_STATE_DIR"_q, canonical);
		process.setProcessEnvironment(env);
		process.setWorkingDirectory(canonical);
		process.setStandardInputFile(QProcess::nullDevice());
		process.setStandardOutputFile(QProcess::nullDevice());
		process.setStandardErrorFile(QProcess::nullDevice());
		deadline.start(10000);
		process.start(executable, QStringList());
#elif defined(Q_OS_WIN)
		const auto executable = QCoreApplication::applicationDirPath() + u"/szchat-helper.exe"_q;
		if (!QFileInfo(executable).isFile()) {
			return fail(tr("Part of SZ Chat is missing. Please install it again."));
		}
		// %LOCALAPPDATA%, which only this person can open and which never leaves the computer.
		const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
#ifdef SZCHAT_LOCAL_ONLY
		const auto state = base + u"/SZChat-Local/Friends"_q;
#else
		const auto state = base + u"/SZChat/Friends"_q;
#endif
		if (!QDir::isAbsolutePath(base) || !QDir().mkpath(state)) {
			return fail(tr("Could not open a private SZ Chat profile."));
		}
		address = state;
		// A name that an earlier helper left behind is not this one's.
		QFile::remove(state + u"/ipc/helper.pipe"_q);
		auto env = QProcessEnvironment::systemEnvironment();
		for (const auto &name : env.keys()) {
			if (name.startsWith("SZFRIENDS_", Qt::CaseInsensitive) || name.startsWith("FRIENDS_", Qt::CaseInsensitive)) {
				env.remove(name);
			}
		}
		env.insert(u"SZFRIENDS_STATE_DIR"_q, QDir::toNativeSeparators(state));
		process.setProcessEnvironment(env);
		process.setWorkingDirectory(state);
		process.setStandardInputFile(QProcess::nullDevice());
		process.setStandardOutputFile(QProcess::nullDevice());
		process.setStandardErrorFile(QProcess::nullDevice());
		deadline.start(20000);
		process.start(executable, QStringList());
#else
		fail(tr("SZ Chat can’t run on this computer."));
#endif
	}

	void poll() {
#ifdef Q_OS_UNIX
		if (closing || greeted) {
			return;
		}
		if (socket.state() == QLocalSocket::UnconnectedState && QFileInfo::exists(address)) {
			struct stat info;
			if (!privateDirectory(QFileInfo(address).absolutePath(), false)
				|| ::lstat(QFile::encodeName(address).constData(), &info)
				|| !S_ISSOCK(info.st_mode)
				|| info.st_uid != ::geteuid()) {
				return fail(tr("The local Friends socket is unsafe."));
			}
			socket.connectToServer(address);
		}
		if (!greeted && !closing) {
			QTimer::singleShot(40, this, &Session::poll);
		}
#elif defined(Q_OS_WIN)
		if (closing || greeted) {
			return;
		}
		if (socket.state() == QLocalSocket::UnconnectedState) {
			if (const auto name = pipeName(address); !name.isEmpty()) {
				socket.connectToServer(name);
			}
		}
		if (!greeted && !closing) {
			QTimer::singleShot(40, this, &Session::poll);
		}
#endif
	}

	void connected() {
		if (closing) {
			return;
		}
#if defined(Q_OS_UNIX) || defined(Q_OS_WIN)
		if (!ourChild(socket.socketDescriptor(), process.processId())) {
			return fail(tr("Another process is using the SZ Chat profile."));
		}
#endif
		greeted = true;
		deadline.start(6000);
		if (!write(hello(owner->_calls)).isEmpty()) {
			fail(tr("SZ Chat had a problem. It is trying again."));
		}
	}

	QString write(const QJsonObject &object) {
		auto frame = QJsonDocument(object).toJson(QJsonDocument::Compact);
		if (frame.size() > kFrameMax) {
			return u"frame_too_large"_q;
		} else if (socket.bytesToWrite() > 2 * kFrameMax) {
			return u"rate_limited"_q;
		}
		frame += '\n';
		return (socket.write(frame) == frame.size()) ? QString() : u"connection_lost"_q;
	}

	void readFrames() {
		while (!closing && socket.canReadLine()) {
			const auto line = socket.readLine();
			if (line.size() > kFrameMax + 1) {
				return malformed();
			}
			if (line.size() == 1) {
				continue;
			}
			const auto doc = QJsonDocument::fromJson(line);
			if (!doc.isObject()) {
				return malformed();
			}
			const auto guard = QPointer<Session>(this);
			handle(doc.object(), line.size());
			if (!guard) {
				return;
			}
		}
		if (!closing && socket.bytesAvailable() > kFrameMax) {
			malformed();
		}
	}

	void handle(const QJsonObject &frame, qsizetype size) {
		const auto type = frame.value("type").toString();
		const auto id = frame.value("re").toString();
		if (!ready) {
			if (!greeted || type != "welcome" || id != "0"
				|| frame.value("protocol").toObject().value("major").toInt() != 1
				|| frame.value("helper").toObject().value("pid").toInteger() != process.processId()) {
				return malformed();
			}
			deadline.stop();
			ready = true;
			Q_EMIT owner->ready(frame);
		} else if (type == "szchat.notification") {
			Q_EMIT owner->notification(frame.value("request").toObject());
		} else if (type == "szchat.withdraw") {
			Q_EMIT owner->withdrawal(frame);
		} else if (type == "goodbye") {
			fail(tr("SZ Chat had a problem. It is trying again."));
		} else if (type == "snapshot") {
			const auto key = frame.value("subscription").toString();
			if (key.isEmpty() || !frame.value("data").isObject() || !frame.value("view").isString()) {
				return malformed();
			}
			if (views.contains(key)) {
				deliver(key, frame);
			} else if (opening) {
				// Friends sends the initial snapshot before the subscribe reply.
				earlyBytes += size;
				if (earlyBytes > 2 * kFrameMax || early.size() >= 32) {
					return malformed();
				}
				early.insert(key, frame);
			}
		} else if (type == "reply" && pending.contains(id) && frame.value("ok").isBool()) {
			finish(id, frame);
		} else {
			malformed();
		}
	}

	void deliver(const QString &key, const QJsonObject &frame) {
		auto it = views.find(key);
		const auto rev = frame.value("rev").toInteger();
		if (it == views.end() || it->name != frame.value("view").toString() || rev <= 0) {
			return malformed();
		}
		if (rev > it->revision) {
			it->revision = rev;
			Q_EMIT owner->snapshot(it->token, it->name, frame.value("data").toObject());
		}
	}

	void finish(const QString &id, const QJsonObject &frame) {
		const auto request = pending.take(id);
		const auto ok = frame.value("ok").toBool();
		auto result = frame.value("result").toObject();
		if (!request.view.isEmpty()) {
			--opening;
			const auto key = result.value("subscription").toString();
			auto first = early.take(key);
			if (!opening) {
				early.clear();
				earlyBytes = 0;
			}
			if (ok) {
				if (key.isEmpty() || views.contains(key)) {
					return malformed();
				}
				result.insert("subscription", id);
				views.insert(key, { id, request.view });
				remote.insert(id, key);
				if (request.cancelled) {
					owner->unsubscribe(id);
				} else if (!first.isEmpty()) {
					const auto guard = QPointer<Session>(this);
					deliver(key, first);
					if (!guard || closing) {
						return;
					}
				}
			}
		}
		Q_EMIT owner->reply(id, ok, result, frame.value("error").toObject());
	}

	void malformed() {
		fail(tr("SZ Chat had a problem. It is trying again."));
	}

	void fail(const QString &message) {
		if (closing) {
			return;
		}
		const auto requests = pending.keys();
		close();
		for (const auto &id : requests) {
			owner->reject(id, u"connection_lost"_q);
		}
		Q_EMIT owner->disconnected(message);
	}

	void close(bool normalStop = false) {
		if (closing) {
			return;
		}
		closing = true;
		ready = false;
		Q_EMIT owner->closing();
		deadline.stop();
		const auto graceful = QDeadlineTimer(1200, Qt::PreciseTimer);
		const auto cancelPending = normalStop && greeted && std::any_of(
			pending.cbegin(), pending.cend(), [](const Request &request) { return request.transferCancel; });
		// Quit can follow a Cancel in the same event turn, while its frame is still in Qt's write buffer.
		if (cancelPending && socket.state() == QLocalSocket::ConnectedState) {
			while (socket.bytesToWrite() > 0 && !graceful.hasExpired()) {
				if (!socket.waitForBytesWritten(int(graceful.remainingTime()))) break;
			}
		}
		socket.abort();
		if (process.state() != QProcess::NotRunning && !process.waitForFinished(int(graceful.remainingTime()))) {
			process.terminate();
			if (!process.waitForFinished(400)) {
				process.kill();
				process.waitForFinished(400);
			}
		}
	}

	FriendsClient *owner;
	QProcess process;
	QLocalSocket socket;
	QTimer deadline;
	QString address;
	QHash<QString, Request> pending;
	QHash<QString, View> views;
	QHash<QString, QString> remote;
	QHash<QString, QJsonObject> early;
	qsizetype earlyBytes = 0;
	int opening = 0;
	bool closing = false;
	bool greeted = false;
	bool ready = false;
};

FriendsClient::FriendsClient(QObject *parent) : QObject(parent) {
}

FriendsClient::~FriendsClient() {
	stop();
}

void FriendsClient::start() {
	if (_session && !_session->closing) {
		return;
	}
	stop();
	_session = std::make_unique<Session>(this);
	QTimer::singleShot(0, _session.get(), [session = _session.get()] {
		if (!session->closing) {
			session->launch();
		}
	});
}

void FriendsClient::stop() {
	if (_session) {
		_session->close(true);
		_session.release()->deleteLater();
	}
}

bool FriendsClient::isReady() const {
	return _session && _session->ready;
}

void FriendsClient::reject(QString id, QString code) {
	QTimer::singleShot(0, this, [this, id, code] {
		const auto text = (code == "frame_too_large")
			? tr("The request is too large.")
			: (code == "rate_limited")
			? tr("SZ Chat is busy. Try again in a moment.")
			: (code == "stale")
			? tr("This view is no longer open.")
			: tr("SZ Chat isn’t ready yet. Try again in a moment.");
		Q_EMIT reply(id, false, {}, { { "code", code }, { "message", text } });
	});
}

QString FriendsClient::send(const QString &type, QJsonObject fields) {
	const auto id = QString::number(++_counter);
	auto *session = _session.get();
	if (!isReady()) {
		reject(id, u"not_ready"_q);
		return id;
	}
	if (session->pending.size() >= kOutstandingMax && type != "unsubscribe") {
		reject(id, u"rate_limited"_q);
		return id;
	}
	if (fields.contains("subscription")) {
		const auto token = fields.value("subscription").toString();
		const auto key = session->remote.value(token);
		if (key.isEmpty()) {
			reject(id, u"stale"_q);
			return id;
		}
		fields.insert("subscription", key);
		if (type == "unsubscribe") {
			session->remote.remove(token);
			session->views.remove(key);
		}
	}
	fields.insert("type", type);
	fields.insert("id", id);
	const auto error = session->write(fields);
	if (!error.isEmpty()) {
		reject(id, error);
		return id;
	}
	const auto view = (type == "open_conversation")
		? u"conversation"_q
		: (type == "subscribe") ? fields.value("view").toString() : QString();
	session->pending.insert(id, { view, false, type == "cancel_transfer" });
	if (!view.isEmpty()) {
		++session->opening;
	}
	return id;
}

QString FriendsClient::subscribe(const QString &view, QJsonObject params) {
	if (view == "conversation") {
		return send(u"open_conversation"_q, params);
	}
	return send(u"subscribe"_q, { { "view", view }, { "params", params } });
}

void FriendsClient::unsubscribe(const QString &token) {
	if (isReady()) {
		if (auto it = _session->pending.find(token); it != _session->pending.end()) {
			it->cancelled = true;
		} else if (_session->remote.contains(token)) {
			send(u"unsubscribe"_q, { { "subscription", token } });
		}
	}
}
