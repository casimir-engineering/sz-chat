#include "../ChatCallEngine.h"
#include "../ChatMedia.h"
#include "../FriendsClient.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QStandardPaths>
#include <QTimer>
#include <QtEndian>

#include <cmath>
#include <cstdio>

#ifndef SZCHAT_LOCAL_ONLY
#error Only for isolated test helpers.
#endif

#ifdef SZCHAT_NATIVE_PROBE
extern "C" bool szqa_decode(const char*, qsizetype);
extern "C" qsizetype szqa_encode(char*, qsizetype, bool);
#endif

namespace {

#ifdef SZCHAT_NATIVE_PROBE
constexpr auto format = "hevc";
#else
constexpr auto format = "avc";
#endif


int sent = 0;
int pictures = 0;
int audio = 0;
int audible = 0;
int video = 0;
bool active = false;
bool stopped = false;
bool viewing = false;
bool camera = false;
bool screen = false;
QString codec;
QString transport;

void report(QJsonObject status) {
	const auto bytes = QJsonDocument(status).toJson(QJsonDocument::Compact);
	puts(bytes.constData());
	fflush(stdout);
}

void finish(bool success) {
	report({
		{ "success", success }, { "transport", transport },
		{ "sent_audio", sent }, { "received_audio", audio }, { "audible", audible },
		{ "sent_video", pictures }, { "received_video", video }, { "codec", codec },
	});
	QCoreApplication::exit(success ? 0 : 1);
}

}

struct ChatMedia::State {};
ChatMedia::ChatMedia(QObject *parent) : QObject(parent) {}
ChatMedia::~ChatMedia() = default;
bool ChatMedia::supported() { return true; }
void ChatMedia::requestMicrophone(QObject *context, std::function<void(bool)> done) {
	QTimer::singleShot(0, context, [done] { done(true); });
}
void ChatMedia::startAudio() { Q_EMIT audioReady(); }
void ChatMedia::setMuted(bool) {}
void ChatMedia::stop() { stopped = true; }
void ChatMedia::setViewing(bool value) { viewing = value; }
void ChatMedia::setVideo(QString kind) {
	camera = kind == "camera";
	screen = kind == "screen";
	Q_EMIT sharingChanged(kind);
}

QJsonObject ChatMedia::poll() {
	auto pcm = QByteArray(1920, Qt::Uninitialized);
	for (auto i = 0; i != 960; ++i) {
		const auto sample = std::sin((sent * 960 + i) * 440. * 6.283185307 / 48000.);
		qToLittleEndian<qint16>(qint16(sample * 12000.), pcm.data() + 2 * i);
	}
	++sent;
	auto fields = QJsonObject{
		{ "audio", QString::fromLatin1(pcm.toBase64()) },
		{ "video_ready", true }, { "video_encoders", QJsonArray{ format } },
		{ "video_decoders", QJsonArray{ format } },
	};
#ifdef SZCHAT_NATIVE_PROBE
	if ((camera || screen) && codec == format && sent % 4 == 0) {
		auto data = QByteArray(192 * 1024, Qt::Uninitialized);
		const auto n = szqa_encode(data.data(), data.size(), screen);
		if (n < 0) finish(false);
		if (n > 0) {
			const auto frame = QJsonDocument::fromJson(data.left(n)).object();
			for (auto it = frame.begin(); it != frame.end(); ++it) fields[it.key()] = it.value();
			++pictures;
		}
	}
#else
	if (camera && codec == "avc" && sent % 5 == 0) {
		// Generated blue 320x240 constrained-baseline IDR, with SPS and PPS.
		fields["video"] =
			"AAAAAWdCwA3ZAUH7ARAAAAMAEAAAAwMg8UKkgAAAAAFoy4PLIAAAAWWIhArxGKAAJ6ccAAS+I4AAguyc"
			"nJycnJycnJycnJycnJycnJyddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
			"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
			"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
			"ddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddde";
		fields["video_kind"] = "camera";
		fields["video_codec"] = "avc";
		fields["video_key"] = true;
		fields["video_width"] = 320;
		fields["video_height"] = 240;
		++pictures;
	}
#endif
	return fields;
}

void ChatMedia::receive(const QJsonObject &response) {
	transport = response.value("transport").toString();
	codec = response.value("video_send_codec").toString();
	for (const auto sample : response.value("audio").toArray()) {
		const auto pcm = QByteArray::fromBase64(sample.toString().toLatin1());
		if (pcm.size() != 1920) return finish(false);
		++audio;
		for (auto i = 0; i < 1920; i += 2) {
			if (qAbs(qFromLittleEndian<qint16>(pcm.constData() + i)) > 1000) {
				++audible;
				break;
			}
		}
	}
	if (viewing && response.value("video_codec") == format && response.contains("video")) {
#ifdef SZCHAT_NATIVE_PROBE
		const auto data = QJsonDocument(response).toJson(QJsonDocument::Compact);
		if (szqa_decode(data.constData(), data.size())) ++video;
#else
		const auto bytes = QByteArray::fromBase64(response.value("video").toString().toLatin1());
		if (bytes.startsWith(QByteArray::fromHex("000001"))
			|| bytes.startsWith(QByteArray::fromHex("00000001"))) ++video;
#endif
	}
}

int main(int argc, char **argv) {
	auto app = QCoreApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	const auto args = app.arguments();
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	if (args.size() == 2 && args[1] == "path") {
		puts(qPrintable(base));
		return 0;
	}
	const auto dial = args.value(1) == "dial";
	const auto peer = args.value(2);
	const auto seconds = args.value(3, "4").toInt();
	const auto mode = args.value(4, "av");
	if ((!dial && args.value(1) != "answer") || peer.isEmpty() || args.size() > 5
		|| seconds < 1 || seconds > 120 || (mode != "av" && mode != "audio")) {
		fputs("Usage: QtDeviceCall path | dial|answer conversation_id [seconds] [av|audio]\n", stderr);
		return 2;
	}
	const auto home = QFileInfo(qEnvironmentVariable("HOME")).canonicalFilePath();
	const auto root = QFileInfo(base).canonicalFilePath();
	if (home.isEmpty() || !root.startsWith(home + '/')
			|| !QFileInfo::exists(base + "/SZChat-Local/Friends/qa-network")) {
		fputs("An isolated test home and seeded qa-network are required.\n", stderr);
		return 2;
	}
	auto client = FriendsClient();
	auto engine = ChatCallEngine(&client);
	auto activate = QString();
	auto conversation = QString();
	auto ending = false;
	auto latest = QString();
	QObject::connect(&client, &FriendsClient::ready, &app, [&] {
		if (!engine.state()["available"].toBool()) return finish(false);
		activate = client.send("activate");
	});
	QObject::connect(&client, &FriendsClient::disconnected, &app, [&] { finish(false); });
	QObject::connect(&client, &FriendsClient::reply, &app, [&](QString id, bool ok) {
		if (id == activate && ok) {
			conversation = client.subscribe("conversation", { { "conversation_id", peer } });
			return;
		}
		if (id != activate && id != conversation) return;
		if (!ok) return finish(false);
		report({ { "ready", true } });
		if (dial) engine.start(peer);
	});
	QObject::connect(&engine, &ChatCallEngine::error, &app, [](QString reason) {
		report({ { "error", reason } });
		finish(false);
	});
	QObject::connect(&engine, &ChatCallEngine::stateChanged, &app, [&](QJsonObject state) {
		const auto phase = state["state"].toString();
		if (phase != latest) {
			latest = phase;
			report({ { "state", phase }, { "route", state["route"].toString() } });
		}
		if (phase == "idle") {
			if (active && !ending) {
				ending = true;
				finish(stopped && audio >= 10 && audible > 0 && (mode == "audio" || (pictures && video)));
			}
			return;
		}
		if (state["conversation_id"].toString() != peer) return finish(false);
		if (phase == "incoming" && !dial && !state["busy"].toBool()) engine.answer();
		if (phase != "active") return;
		if (!active) {
			active = true;
#ifdef SZCHAT_NATIVE_PROBE
			QTimer::singleShot(seconds * 600, &app, [&] {
				engine.setScreen(true);
			});
#endif
			QTimer::singleShot(seconds * 1000, &app, [&] {
				ending = true;
				engine.end();
				QTimer::singleShot(150, &app, [&] {
					finish(stopped && audio >= 10 && audible > 0 && (mode == "audio" || (pictures && video)));
				});
			});
		}
		if (state["video_send_codec"] == format && !camera && !screen) engine.setCamera(true);
		if (state["video_kind"] != "off" && !viewing && !screen) engine.setViewing(true);
	});
	QTimer::singleShot(60000 + 1000 * seconds, &app, [] { finish(false); });
	client.start();
	const auto result = app.exec();
	client.stop();
	return result;
}
