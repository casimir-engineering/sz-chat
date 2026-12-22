#include "../FriendsClient.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLocalServer>
#include <QLocalSocket>
#include <QSet>
#include <QStandardPaths>
#include <QTimer>

#include <cstdio>
#include <sys/stat.h>
#include <unistd.h>

namespace {

void check(bool condition, const char *what) {
	if (!condition) {
		std::fprintf(stderr, "FAIL %s\n", what);
		std::exit(1);
	}
}

QString profile() {
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation)
		+ "/SZChat-Local/Friends";
}

QString endpoint(const QString &state) {
	const auto primary = state + "/ipc/helper.sock";
	if (primary.toUtf8().size() < 104) {
		return primary;
	}
#ifdef Q_OS_MAC
	char temp[1024];
	check(::confstr(_CS_DARWIN_USER_TEMP_DIR, temp, sizeof(temp)) > 0, "temp dir");
	const auto base = QString::fromUtf8(temp);
#else
	const auto base = qEnvironmentVariable("XDG_RUNTIME_DIR", "/tmp");
#endif
	auto hash = quint64(0xcbf29ce484222325ULL);
	for (const auto c : state.toUtf8()) {
		hash = (hash ^ quint8(c)) * 0x100000001b3ULL;
	}
	return QDir(base).filePath(QString("szfriends-%1/helper.sock").arg(hash, 16, 16, QLatin1Char('0')));
}

void privateDir(const QString &path) {
	check(QDir().mkpath(path), "create test directory");
	check(::chmod(QFile::encodeName(path).constData(), 0700) == 0, "private directory");
}

int fake() {
	const auto state = qEnvironmentVariable("SZFRIENDS_STATE_DIR");
	check(state == QFileInfo(profile()).canonicalFilePath(), "dedicated profile");
	check(!qEnvironmentVariableIsSet("SZFRIENDS_DOWNLOADS_DIR"), "download override removed");
	check(!qEnvironmentVariableIsSet("FRIENDS_HOST"), "host override removed");
	const auto path = endpoint(state);
	privateDir(QFileInfo(path).absolutePath());
	auto server = QLocalServer();
	check(server.listen(path), "fixture socket");
	check(server.waitForNewConnection(3000), "client connection");
	auto *socket = server.nextPendingConnection();
	const auto get = [&] {
		while (!socket->canReadLine()) {
			check(socket->waitForReadyRead(3000), "read client frame");
		}
		return QJsonDocument::fromJson(socket->readLine()).object();
	};
	const auto line = [](const QJsonObject &frame) {
		return QJsonDocument(frame).toJson(QJsonDocument::Compact) + '\n';
	};
	const auto send = [&](QByteArray bytes) {
		check(socket->write(bytes) == bytes.size(), "write fixture");
		socket->flush();
	};
	const auto hello = get();
	check(hello["type"] == "hello" && hello["protocol"]["major"] == 1, "handshake");
	check(hello["capabilities"].toArray().contains("nearby.requests"), "requests capability");
	const auto welcome = line({
		{ "type", "welcome" }, { "re", hello["id"] },
		{ "protocol", QJsonObject{ { "major", 1 }, { "minor", 0 } } },
		{ "helper", QJsonObject{ { "pid", QCoreApplication::applicationPid() } } },
	});
	send(welcome.left(4));
	::usleep(5000);
	send(welcome.mid(4));
	const auto scenario = qEnvironmentVariable("SZCHAT_IPC_FIXTURE");
	if (scenario == "oversize") {
		send(QByteArray(8388609, 'x'));
		while (socket->bytesToWrite() > 0 && socket->waitForBytesWritten(1500)) {
		}
	} else if (scenario == "invalid") {
		send("[1,2]\n");
	} else {
		auto seen = QSet<QString>();
		for (auto i = 0; i < 10; ++i) {
			const auto request = get();
			const auto type = request["type"].toString();
			const auto id = request["id"].toString();
			check(!id.isEmpty() && !seen.contains(id), "unique request ID");
			seen.insert(id);
			auto result = QJsonObject();
			auto frames = QByteArray();
			if (type == "subscribe" || type == "open_conversation") {
				const auto view = (type == "subscribe") ? request["view"].toString() : QString("conversation");
				if (view == "conversation") {
					check(request["conversation_id"] == "friend_1", "open conversation fields");
				} else if (view == "group_conversation") {
					check(request["params"]["group_id"] == "group_1", "group params");
				}
				const auto key = "s_" + view;
				result["subscription"] = key;
				frames = line({
					{ "type", "snapshot" }, { "subscription", key }, { "view", view },
					{ "rev", 1 }, { "data", QJsonObject{ { "name", "Zoë\n航" } } },
				});
			} else if (type == "send_files") {
				check(request["files"].toArray().first()["path"] == "/synthetic/item", "file fields");
			} else if (type == "send_message") {
				check(request["text"] == "Hi\n🙂", "text fields");
			} else if (type == "unsubscribe") {
				check(request["subscription"] == "s_nearby", "pending unsubscribe");
			} else if (type == "load_earlier") {
				check(request["subscription"] == "s_conversation", "translate local token");
			} else {
				check(false, "unexpected intent");
			}
			frames += line({
				{ "type", "reply" }, { "re", id }, { "ok", true }, { "result", result },
			});
			send(frames);
		}
	}
	if (socket->state() == QLocalSocket::ConnectedState) {
		socket->waitForDisconnected(3000);
	}
	server.close();
	QFile marker(state + "/closed");
	check(marker.open(QIODevice::WriteOnly), "record shutdown");
	return 0;
}

int run() {
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	const auto root = qEnvironmentVariable("SZCHAT_FIXTURE_ROOT");
	check(!root.isEmpty() && (base.startsWith(root + "/")
		|| ("/private" + base).startsWith(root + "/")), "tests require temporary HOME");
	const auto scenario = qEnvironmentVariable("SZCHAT_IPC_FIXTURE");
	auto client = FriendsClient();
	auto wrong = QLocalServer();
	if (scenario == "symlink") {
		privateDir(base);
		check(QFile::link(base, base + "/SZChat-Local"), "make fixture symlink");
	} else if (scenario == "peer") {
		privateDir(base + "/SZChat-Local");
		privateDir(profile());
		const auto path = endpoint(QFileInfo(profile()).canonicalFilePath());
		privateDir(QFileInfo(path).absolutePath());
		check(wrong.listen(path), "other process socket");
	}
	auto expected = QHash<QString, QString>();
	auto delivered = QSet<QString>();
	auto replies = 0;
	auto rejected = false;
	auto ready = false;
	auto completed = false;
	QObject::connect(&client, &FriendsClient::disconnected, [&](QString why) {
		check(!why.isEmpty(), "disconnect reason");
		check(scenario != "normal", "unexpected disconnect");
		const auto handshake = scenario == "invalid" || scenario == "oversize";
		check(ready == handshake && !client.isReady(), "refuse invalid service or frame");
		if (auto *untrusted = wrong.hasPendingConnections() ? wrong.nextPendingConnection() : nullptr) {
			check(!untrusted->bytesAvailable(), "never greet wrong process");
		}
		completed = true;
		QCoreApplication::quit();
	});
	QObject::connect(&client, &FriendsClient::ready, [&](QJsonObject) {
		check(client.isReady(), "ready state");
		ready = true;
		if (scenario != "normal") {
			return;
		}
		for (const auto view : { "list", "profile", "groups", "group_conversation", "conversation" }) {
			expected.insert(client.subscribe(view, {
				{ "conversation_id", "friend_1" }, { "group_id", "group_1" },
			}), view);
		}
		client.unsubscribe(client.subscribe("nearby"));
		client.send("send_message", { { "text", "Hi\n🙂" }, { "id", "0" }, { "type", "hello" } });
		client.send("send_files", { { "files", QJsonArray{ QJsonObject{ { "path", "/synthetic/item" } } } } });
		client.send("send_message", { { "text", QString(8388608, 'a') } });
	});
	QObject::connect(&client, &FriendsClient::snapshot, [&](QString token, QString view, QJsonObject data) {
		check(expected.value(token) == view && !delivered.contains(token), "scoped early snapshot");
		check(data["name"] == "Zoë\n航", "utf8 line framing");
		delivered.insert(token);
		if (view == "conversation") {
			client.send("load_earlier", { { "subscription", token } });
		}
	});
	QObject::connect(&client, &FriendsClient::reply, [&](QString id, bool ok, QJsonObject result, QJsonObject error) {
		if (!ok) {
			check(error["code"] == "frame_too_large", "local oversized rejection");
			rejected = true;
		} else {
			if (expected.contains(id)) {
				check(result["subscription"] == id && delivered.contains(id), "snapshot before local reply");
			}
			++replies;
		}
		if (replies == 10 && rejected) {
			check(delivered.size() == 5, "five active subscriptions");
			client.stop();
			check(!client.isReady() && QFileInfo::exists(profile() + "/closed"), "orderly close");
			completed = true;
			QCoreApplication::quit();
		}
	});
	QTimer::singleShot(8000, qApp, [] { check(false, "timeout"); });
	client.start();
	QCoreApplication::exec();
	check(completed, "scenario completed");
	return 0;
}

}

int main(int argc, char **argv) {
	auto app = QCoreApplication(argc, argv);
	return (QFileInfo(app.applicationFilePath()).fileName() == "szchat-helper") ? fake() : run();
}
