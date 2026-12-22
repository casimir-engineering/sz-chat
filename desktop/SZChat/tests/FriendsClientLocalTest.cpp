#include "../FriendsClient.h"

#include <QCoreApplication>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QSet>
#include <QStandardPaths>
#include <QTimer>

#include <cstdio>

namespace {

void check(bool condition, const char *message) {
	if (!condition) {
		std::fprintf(stderr, "FAIL %s\n", message);
		std::exit(1);
	}
}

}

int main(int argc, char **argv) {
	auto app = QCoreApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	const auto root = qEnvironmentVariable("SZCHAT_FIXTURE_ROOT");
	check(!root.isEmpty() && (base.startsWith(root + "/")
		|| ("/private" + base).startsWith(root + "/")), "unexpected profile root");
	const auto state = base + "/SZChat-Local/Friends";
	check(!QFileInfo::exists(state), "profile must start empty");

	auto client = FriendsClient();
	auto pass = 0;
	auto previous = QString();
	auto saved = QString();
	auto updated = false;
	auto writing = false;
	auto advancing = false;
	auto identity = QString();
	auto views = QHash<QString, QString>();
	auto received = QSet<QString>();
	auto acknowledged = QSet<QString>();
	const auto name = QString::fromUtf8("Synthetic 湖");

	const auto advance = [&] {
		if (advancing || received.size() != 4 || acknowledged.size() != 4) {
			return;
		}
		if (!pass && !writing) {
			writing = true;
			saved = client.send("set_name", { { "name", name } });
			return;
		}
		if (!updated || !saved.isEmpty()) {
			return;
		}
		advancing = true;
		QTimer::singleShot(0, &client, [&] {
			client.stop();
			check(!client.isReady(), "client closed");
			check(QFileInfo::exists(state + "/friends.sqlite"), "profile database created");
			if (++pass == 2) {
				app.quit();
				return;
			}
			views.clear();
			received.clear();
			acknowledged.clear();
			updated = advancing = false;
			client.start();
		});
	};

	QObject::connect(&client, &FriendsClient::ready, [&](QJsonObject welcome) {
		const auto capabilities = welcome["capabilities"].toArray();
		const auto strings = welcome["strings"].toObject();
		if (!pass) {
			std::printf("Capabilities %s\n", QJsonDocument(capabilities).toJson(QJsonDocument::Compact).constData());
		}
		for (const auto feature : { "nearby.network", "messages.cancel", "messages.status",
				"groups", "groups.owner", "conversation.preview", "files.again", "devices" }) {
			check(capabilities.contains(feature), feature);
		}
		check(!capabilities.contains("online") && !capabilities.contains("host.checkin"), "offline build");
		for (const auto key : { "requests", "cancel_request", "recent_friends" }) {
			check(!strings.value(key).toString().isEmpty(), key);
		}
		const auto pid = QString::number(welcome["helper"].toObject()["pid"].toInteger());
		check(pid != previous, "independent process after restart");
		previous = pid;
		for (const auto view : { "list", "profile", "nearby", "groups" }) {
			views.insert(client.subscribe(view), view);
		}
	});
	QObject::connect(&client, &FriendsClient::disconnected, [](QString why) {
		check(false, qPrintable(why));
	});
	QObject::connect(&client, &FriendsClient::reply, [&](QString id, bool ok, QJsonObject result, QJsonObject error) {
		check(ok, qPrintable(error.value("code").toString()));
		if (id == saved) {
			saved.clear();
		} else {
			check(views.contains(id) && result.value("subscription") == id, "subscription reply");
			acknowledged.insert(id);
		}
		advance();
	});
	QObject::connect(&client, &FriendsClient::snapshot, [&](QString token, QString view, QJsonObject data) {
		check(views.value(token) == view, "subscription routing");
		if (view == "profile") {
			const auto profileId = data["id"].toObject()["friends_id"].toString();
			check(!profileId.isEmpty(), "new identity");
			if (identity.isEmpty()) {
				identity = profileId;
			}
			check(identity == profileId, "stable profile identity");
			updated = data["name"].toObject()["value"] == name;
			check(!pass || updated, "profile name survives restart");
		} else if (view == "list") {
			check(data["rows"].isArray(), "list rows");
			for (const auto &row : data["rows"].toArray()) {
				check(row.toObject().value("kind") == "you", "isolated list has no contacts");
			}
		} else if (view == "nearby") {
			check(data["people"].isArray() && data["people"].toArray().isEmpty(), "isolated Nearby");
		} else if (view == "groups") {
			check(data["groups"].isArray() && data["groups"].toArray().isEmpty(), "isolated groups");
		}
		received.insert(token);
		advance();
	});
	QTimer::singleShot(15000, &client, [] { check(false, "local helper timeout"); });
	client.start();
	app.exec();
	check(pass == 2, "two independent connections");
	std::puts("local helper welcome, list, profile save, nearby, groups and restart passed");
	return 0;
}
