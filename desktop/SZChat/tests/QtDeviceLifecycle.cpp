#include "../ChatCallEngine.h"
#include "../ChatMedia.h"
#include "../FriendsClient.h"

#include <QCoreApplication>
#include <QElapsedTimer>
#include <QJsonArray>
#include <QPointer>
#include <QThread>

#include <cassert>
#include <cstdio>

namespace {

struct Request {
	QString id;
	QString command;
	QJsonObject fields;
};

QList<Request> requests;
std::function<void(bool)> permission;
QPointer<ChatMedia> media;
int starts = 0;
int stops = 0;
bool watching = false;
bool watchingDuringReceive = false;
QString source;
QString sendCodec;
bool supportedBackend = true;

Request take(const QString &command) {
	auto timer = QElapsedTimer();
	timer.start();
	while (requests.isEmpty() && timer.elapsed() < 1200) {
		QCoreApplication::processEvents();
		QThread::msleep(1);
	}
	assert(!requests.isEmpty());
	const auto request = requests.takeFirst();
	assert(request.command == command);
	return request;
}

QJsonObject call(const QString &phase, const QString &route = "lan") {
	return {
		{ "call_id", "abc123" }, { "state", phase }, { "conversation_id", "friend" },
		{ "route", route }, { "transport", "udp" },
	};
}

QJsonObject active(const QString &kind) {
	auto data = call("active");
	data["video_kind"] = kind;
	data["video_ready"] = true;
	data["video_send_codec"] = "hevc";
	data["video_receive_codec"] = "avc";
	data["audio"] = QJsonArray{ "private" };
	data["video"] = "private";
	return data;
}

}

struct FriendsClient::Session {};
FriendsClient::FriendsClient(QObject *parent) : QObject(parent) {}
FriendsClient::~FriendsClient() = default;
void FriendsClient::start() {
	Q_EMIT ready({ { "capabilities", QJsonArray{ "calls.direct", "calls.group", "calls.group.media" } } });
}
bool FriendsClient::isReady() const { return true; }
QString FriendsClient::send(const QString &command, QJsonObject fields) {
	const auto key = QString::number(++_counter);
	requests.push_back({ key, command, fields });
	return key;
}

struct ChatMedia::State {};
ChatMedia::ChatMedia(QObject *parent) : QObject(parent) { media = this; }
ChatMedia::~ChatMedia() = default;
bool ChatMedia::supported() { return supportedBackend; }
void ChatMedia::requestMicrophone(QObject *, std::function<void(bool)> done) {
	permission = done;
}
void ChatMedia::startAudio() { ++starts; }
void ChatMedia::setMuted(bool) {}
void ChatMedia::stop() {
	++stops;
	watching = false;
	source.clear();
}
void ChatMedia::setViewing(bool value) { watching = value; }
void ChatMedia::setVideo(QString kind) {
	source = kind;
	Q_EMIT sharingChanged(kind);
}
QJsonObject ChatMedia::poll() {
	return {
		{ "audio", "private" }, { "video", "private" },
		{ "video_kind", source.isEmpty() ? "camera" : source },
	};
}
void ChatMedia::receive(const QJsonObject &response) {
	sendCodec = response.value("video_send_codec").toString();
	watchingDuringReceive = watching;
}

int main(int argc, char **argv) {
	auto app = QCoreApplication(argc, argv);
	auto client = FriendsClient();
	auto engine = ChatCallEngine(&client);
	auto foreground = false;
	engine.canPresentVideo = [&] { return foreground; };
	auto errors = 0;
	QObject::connect(&engine, &ChatCallEngine::error, &app, [&] { ++errors; });
	const auto reply = [&](QString command, QJsonObject data) {
		client.reply(take(command).id, true, data, {});
	};
	client.ready({ { "capabilities", QJsonArray{} } });
	assert(!engine.state()["available"].toBool());
	client.start();
	assert(engine.state()["available"].toBool());
	reply("call_poll", { { "state", "idle" } });

	engine.start("friend");
	assert(permission && requests.isEmpty());
	engine.end();
	permission(true);
	assert(requests.isEmpty() && starts == 0);
	engine.start("friend");
	permission(false);
	assert(requests.isEmpty() && errors == 1);

	engine.start("friend");
	permission(true);
	engine.end();
	reply("call_start", call("outgoing"));
	assert(take("call_end").fields["call_id"] == "abc123" && starts == 0);

	reply("call_poll", call("active"));
	take("call_end");
	assert(starts == 0 && errors == 2);
	reply("call_poll", call("incoming", "relay"));
	take("call_end");
	assert(starts == 0 && errors == 3);

	reply("call_poll", call("incoming"));
	assert(starts == 0);
	engine.answer();
	engine.end();
	permission(true);
	take("call_end");
	assert(requests.isEmpty() && starts == 0);

	reply("call_poll", call("incoming"));
	engine.answer();
	permission(true);
	reply("call_accept", active("camera"));
	assert(starts == 1 && !watching && source.isEmpty() && sendCodec == "hevc");
	assert(!engine.state().contains("audio") && !engine.state().contains("video"));
	engine.setMuted(true);
	const auto muted = take("call_poll");
	assert(!muted.fields.contains("audio") && !muted.fields.contains("video"));
	engine.setViewing(true);
	assert(watching);
	client.reply(muted.id, true, active("screen"), {});
	assert(!watching && !watchingDuringReceive);
	foreground = true;
	reply("call_poll", active("screen"));
	assert(watchingDuringReceive && engine.state()["auto_view"].toBool() && source.isEmpty());
	foreground = false;
	reply("call_poll", active("screen"));
	assert(!watchingDuringReceive);
	foreground = true;
	reply("call_poll", active("screen"));
	assert(watchingDuringReceive);
	reply("call_poll", active("camera"));
	assert(watchingDuringReceive && engine.state()["auto_view"].toBool() && source.isEmpty());
	reply("call_poll", active("screen"));
	engine.setViewing(false);
	reply("call_poll", active("screen"));
	assert(!watchingDuringReceive && !engine.state()["auto_view"].toBool());
	engine.setViewing(true);
	engine.setMuted(false);
	engine.setCamera(true);
	const auto camera = take("call_poll");
	assert(camera.fields.contains("audio") && camera.fields.contains("video") && watching);
	auto changed = active("screen");
	changed["video_send_codec"] = "avc";
	changed["video_paused"] = true;
	client.reply(camera.id, true, changed, {});
	assert(engine.state()["video_paused"].toBool() && watchingDuringReceive);
	const auto paused = take("call_poll");
	assert(paused.fields.contains("audio") && !paused.fields.contains("video"));
	assert(!paused.fields.contains("video_kind") && source == "camera");
	changed["video_paused"] = false;
	changed["video_probing"] = true;
	client.reply(paused.id, true, changed, {});
	const auto probing = take("call_poll");
	assert(probing.fields.contains("video") && engine.state()["video_probing"].toBool());
	changed["video_probing"] = false;
	client.reply(probing.id, true, changed, {});
	assert(sendCodec == "avc" && watchingDuringReceive);
	engine.setScreen(true);
	engine.setViewing(true);
	assert(!watching && source == "screen");
	engine.setScreen(false);
	const auto delayed = take("call_poll");
	engine.end();
	take("call_end");
	client.reply(delayed.id, true, active("screen"), {});
	assert(starts == 1 && stops == 1 && engine.state()["state"] == "idle");

	engine.start("friend");
	permission(true);
	auto dialing = call("outgoing", "");
	dialing["connecting"] = true;
	reply("call_start", dialing);
	assert(starts == 1 && engine.state()["connecting"].toBool());
	reply("call_poll", active("off"));
	assert(starts == 2);
	reply("call_poll", call("active", "relay"));
	take("call_end");
	assert(stops == 2 && errors == 4);

	engine.start("friend");
	permission(true);
	reply("call_start", call("outgoing"));
	auto wrong = active("off");
	wrong["conversation_id"] = "other";
	reply("call_poll", wrong);
	take("call_end");
	assert(starts == 2 && errors == 5);

	reply("call_poll", call("incoming"));
	engine.answer();
	permission(true);
	reply("call_accept", active("off"));
	assert(starts == 3);
	reply("call_poll", active("camera"));
	engine.setCamera(true);
	engine.setViewing(true);
	media->viewingFailed("decoder unavailable");
	assert(!watching && source == "camera" && errors == 6);
	engine.setViewing(true);
	media->videoFailed("encoder unavailable");
	assert(watching && source == "off" && errors == 7);
	media->audioFailed("microphone unavailable");
	take("call_end");
	assert(stops == 3 && !watching && errors == 8);

	reply("call_poll", call("incoming"));
	engine.answer();
	permission(true);
	reply("call_accept", active("off"));
	assert(starts == 4);
	client.closing();
	assert(stops == 4 && !engine.state()["available"].toBool());
	client.start();
	engine.startGroup("room");
	permission(true);
	const auto start = take("call_start");
	assert(start.fields["group_id"] == "room" && !start.fields.contains("conversation_id"));
	auto group = call("outgoing", "mixed");
	group["conversation_id"] = "room";
	group["group_id"] = "room";
	group["conference"] = true;
	group["host"] = true;
	client.reply(start.id, true, group, {});
	group["state"] = "active";
	group["participants"] = 3;
	reply("call_poll", group);
	assert(starts == 5 && engine.state()["participants"] == 3);
	engine.end();
	take("call_end");
	group["route"] = "bluetooth";
	group["state"] = "incoming";
	group["host"] = false;
	group["host_name"] = "Ada";
	reply("call_poll", group);
	engine.answer();
	permission(true);
	group["state"] = "active";
	group["video_send_codec"] = "avc";
	group["video_ready"] = true;
	reply("call_accept", group);
	engine.setCamera(true);
	assert(starts == 6 && source.isEmpty());
	group["host"] = true;
	group["route"] = "mixed";
	reply("call_poll", group);
	take("call_end");
	assert(stops == 6);
	client.closing();
	client.start();
	group["conference_media"] = true;
	group["state"] = "incoming";
	group["host"] = false;
	group["route"] = "lan";
	reply("call_poll", group);
	engine.answer();
	permission(true);
	group["state"] = "active";
	group["video_kind"] = "camera";
	group["video_receive_codec"] = "avc";
	group["video_sources"] = QJsonArray{
		QJsonObject{{ "id", "a" }, { "kind", "camera" }, { "name", "Ada" }},
		QJsonObject{{ "id", "b" }, { "kind", "camera" }, { "name", "Bo" }},
	};
	group["video_source"] = "a";
	reply("call_accept", group);
	engine.setCamera(true);
	engine.setViewing(true);
	assert(starts == 7 && source == "camera" && watching);
	group["video_source"] = "b";
	reply("call_poll", group);
	assert(!watching && !watchingDuringReceive && source == "camera");
	engine.setViewing(true);
	engine.focusSource("a");
	assert(!watching);
	engine.setViewing(true);
	assert(!watching);
	const auto focus = take("call_poll");
	assert(focus.fields["video_focus"] == "a");
	group["video_source"] = "a";
	client.reply(focus.id, true, group, {});
	engine.setViewing(true);
	assert(watching);
	group["video_gallery"] = true;
	reply("call_poll", group);
	assert(!watching);
	engine.focusSource("");
	auto presentation = group;
	presentation["video_kind"] = "screen";
	auto participants = group["video_sources"].toArray();
	participants[0] = QJsonObject{{"id","a"},{"kind","screen"},{"name","Ada"}};
	presentation["video_sources"] = participants;
	reply("call_poll", presentation);
	assert(watchingDuringReceive && engine.state()["auto_view"].toBool());
	const auto automatic = take("call_poll");
	assert(!automatic.fields["video_gallery"].toBool());
	participants[1] = QJsonObject{{"id","b"},{"kind","screen"},{"name","Bo"}};
	presentation["video_sources"] = participants;
	client.reply(automatic.id, true, presentation, {});
	assert(!watchingDuringReceive);
	reply("call_poll", group);
	assert(!watchingDuringReceive);
	engine.setViewing(true);
	engine.focusSource("");
	const auto gallery = take("call_poll");
	assert(gallery.fields["video_gallery"].toBool() && !gallery.fields["video_grid"].toBool());
	group["video_source"] = "b";
	client.reply(gallery.id, true, group, {});
	assert(watching && watchingDuringReceive);
	auto empty = group;
	empty["video_sources"] = QJsonArray();
	empty["video_kind"] = "off";
	reply("call_poll", empty);
	assert(!watching && !watchingDuringReceive);
	reply("call_poll", group);
	assert(!watching);
	engine.setViewing(true);
	engine.focusSource("!grid");
	const auto grid = take("call_poll");
	assert(grid.fields["video_grid"].toBool() && grid.fields["video_focus"] == "");
	client.reply(grid.id, true, group, {});
	engine.focusSource("a");
	const auto pin = take("call_poll");
	assert(pin.fields["video_focus"] == "a" && !pin.fields["video_grid"].toBool());
	group["video_source"] = "a";
	client.reply(pin.id, true, group, {});
	assert(watching);
	engine.setMuted(true);
	group["continuing"] = true;
	group["reconnecting"] = true;
	group["route"] = "mixed";
	group["transport"] = "mixed";
	reply("call_poll", group);
	assert(!watching && !watchingDuringReceive && engine.state()["muted"].toBool());
	group["reconnecting"] = false;
	reply("call_poll", group);
	assert(engine.state()["continuing"].toBool() && starts == 7 && stops == 6);
	const auto post = take("call_poll");
	assert(!post.fields.contains("audio"));
	engine.end();
	take("call_end");
	assert(stops == 7);
	client.closing();
	supportedBackend = false;
	auto unavailable = ChatCallEngine(&client);
	client.start();
	assert(!unavailable.state()["available"].toBool());
	puts("Qt call lifecycle passed");
}
