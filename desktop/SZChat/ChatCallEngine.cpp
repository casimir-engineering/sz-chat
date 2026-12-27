#include "ChatCallEngine.h"

#include "ChatMedia.h"
#include "ChatGallery.h"
#include "FriendsClient.h"

#include <QElapsedTimer>
#ifdef Q_OS_MACOS
#include <os/log.h>
#endif
#include <QJsonArray>
#include <QPointer>
#include <QSettings>
#include <QTimer>

namespace {

bool videoSource(const QString &kind) {
	return kind == "camera" || kind == "screen";
}

}

struct ChatCallEngine::Session final : QObject {
	enum class Request { Poll, Start, Accept };

	Session(ChatCallEngine *owner, FriendsClient *client)
	: owner(owner)
	, client(client) {
		publish();
		if (!ChatMedia::supported()) return;
		client->enableCalls();
		next.setSingleShot(true);
		next.setTimerType(Qt::PreciseTimer);
		watchdog.setSingleShot(true);
		connect(&next, &QTimer::timeout, this, &Session::poll);
		connect(&watchdog, &QTimer::timeout, this, [this] {
			const auto notify = request != Request::Poll || !id().isEmpty();
			pending.clear();
			end();
			if (enabled) next.start(800);
			if (notify) Q_EMIT this->owner->error(tr("The call connection timed out."));
		});
		connect(client, &FriendsClient::ready, this, [this](QJsonObject welcome) {
			multi = welcome["capabilities"].toArray().contains("calls.group.media");
			groups = welcome["capabilities"].toArray().contains("calls.group");
			enabled = welcome["capabilities"].toArray().contains("calls.direct");
			reset();
		});
		const auto closed = [this] {
			enabled = false;
			reset();
		};
		connect(client, &FriendsClient::closing, this, closed);
		connect(client, &FriendsClient::disconnected, this, closed);
		connect(client, &FriendsClient::reply, this, &Session::reply);
	}

	~Session() override {
		release(id());
		stopMedia();
	}

	QString phase() const { return call.value("state").toString("idle"); }
	QString id() const { return call.value("call_id").toString(); }
	QString remote() const { return call.value("video_kind").toString("off"); }
	bool busy() const { return asking || (!pending.isEmpty() && request != Request::Poll); }

	void publish() {
		auto state = call;
		state["state"] = phase();
		state["call_id"] = id();
		state["available"] = enabled;
		state["groups"] = groups && enabled;
		state["group_media_available"] = multi && groups && enabled;
		state["video_focus"] = focus;
		state["video_grid"] = grid;
		state["busy"] = busy();
		state["muted"] = muted;
		state["camera"] = source == "camera";
		state["screen"] = source == "screen";
		state["viewing"] = viewing;
		state["auto_view"] = autoView;
		state["text_priority"] = textPriority;
		state["video_kind"] = remote();
		if (id().isEmpty() && !over.isEmpty()) state["reason"] = over;
		if (state == published) return;
		published = state;
		Q_EMIT owner->stateChanged(state);
	}

	// A call that still rings is declined only when the person says so. Anything else that ends it here leaves it missed.
	void release(const QString &key, bool declined = false, const QString &reason = {}) {
		if (client && client->isReady() && !key.isEmpty()) {
			auto fields = QJsonObject{ { "call_id", key } };
			if (!reason.isEmpty()) fields["reason"] = reason;
			if (!declined && phase() == "incoming") fields["unanswered"] = true;
			client->send("call_end", fields);
		}
	}

	void stopMedia() {
		if (!media) return;
		auto *old = media;
		media = nullptr;
		old->disconnect(this);
		old->stop();
		old->deleteLater();
	}

	void reset() {
		++generation;
		asking = false;
		authorized = false;
		hosting = false;
		grid = false;
		focus.clear();
		aborting = false;
		muted = false;
		viewing = false;
		autoView = false;
		videoHidden = false;
		source.clear();
		peer.clear();
		pending.clear();
		call = {};
		watchdog.stop();
		next.stop();
		stopMedia();
		if (enabled) next.start(0);
#ifdef Q_OS_MACOS
		videoWindow.invalidate();
		videoSent = videoReceived = videoWidth = videoHeight = videoPeak = videoKeys = 0;
#endif
		publish();
	}

	void end(bool declined = false, const QString &reason = {}) {
		// A start reply carries the first usable ID. Cancel that ID even if
		// the user closes the call before the helper finishes dialing.
		if (request == Request::Start && !pending.isEmpty()) {
			aborting = true;
			return;
		}
		release(id(), declined, reason);
		reset();
	}

	void authorize(const QString &conversation, bool answer, bool group = false) {
		if (group && !groups) return;
		if (!enabled || busy() || conversation.isEmpty()
			|| phase() != (answer ? "incoming" : "idle")) {
			return;
		}
		asking = true;
		const auto token = ++generation;
		publish();
		ChatMedia::requestMicrophone(this, [=, this](bool granted) {
			if (generation != token || !asking || !enabled) return;
			asking = false;
			if (!granted) {
				end();
				Q_EMIT owner->error(tr("Allow microphone access to make calls."));
				return;
			}
			peer = conversation;
			if (answer) {
				send(Request::Accept, "call_accept", { { "call_id", id() } });
			} else {
				hosting = group;
				send(Request::Start, "call_start", { { group ? "group_id" : "conversation_id", peer } });
			}
			publish();
		});
	}

	void send(Request type, const QString &command, QJsonObject fields) {
		next.stop();
		request = type;
		timer.start();
		pending = client->send(command, fields);
		watchdog.start(3000);
	}

	void poll() {
		if (!enabled || !client || !client->isReady() || !pending.isEmpty()) return;
		auto fields = QJsonObject();
		if (media) {
			fields = media->poll();
			if (!media) return;
			if (muted || call.value("reconnecting").toBool()) fields.remove("audio");
			if (call.value("conference_media").toBool()) {
				fields["video_focus"] = focus;
				if (ChatGallery::supported(call)) {
					fields["video_gallery"] = viewing && !autoView;
					fields["video_grid"] = viewing && grid;
				}
			} else if (call.value("conference").toBool()) {
				fields[hosting ? "video_decoders" : "video_encoders"] = QJsonArray();
			}
			const auto kind = fields.value("video_kind").toString();
			if (source.isEmpty() || kind != source || call.value("video_paused").toBool()) {
				// Even a late frame from the capture queue must respect a pause.
				// Keep the negotiated formats and peer feedback flowing in both directions.
				for (const auto field : { "video", "video_width", "video_height",
						"video_key", "video_rotation", "video_codec" }) fields.remove(field);
				if (source.isEmpty() || kind == "off") fields["video_kind"] = "off";
				else fields.remove("video_kind");
			}
		}
		if (!id().isEmpty()) fields["call_id"] = id();
#ifdef Q_OS_MACOS
		if (fields.contains("video")) {
			++videoSent;
			videoKeys += int(fields["video_key"].toBool());
			videoWidth = fields["video_width"].toInt();
			videoHeight = fields["video_height"].toInt();
			const auto data = fields["video"].toString();
			const auto bytes = int(data.size() / 4) * 3 - int(data.endsWith('=')) - int(data.endsWith("=="));
			videoPeak = qMax(videoPeak, bytes);
		}
#endif
		send(Request::Poll, "call_poll", fields);
	}

	void reply(QString key, bool ok, const QJsonObject &result) {
		if (!enabled || key.isEmpty() || key != pending) return;
		pending.clear();
		watchdog.stop();
		const auto type = result.value("state").toString();
		const auto incomingId = result.value("call_id").toString();
		const auto conversation = result.value("conversation_id").toString();
		if (aborting) {
			if (ok && conversation == peer) release(incomingId);
			return reset();
		}
		if (!ok || type.isEmpty()) {
			const auto notify = request != Request::Poll || !id().isEmpty();
			end();
			if (enabled) next.start(800);
			if (notify) Q_EMIT owner->error(tr("Couldn’t connect the call. Try again."));
			return;
		}
		if (type == "idle") {
			if (id().isEmpty() && request == Request::Poll) {
				next.start(650);
				return;
			}
			const auto connecting = call.value("connecting").toBool();
			const auto name = call.value("name").toString();
			const auto reason = result.value("reason").toString();
			over = reason;
			reset();
			over.clear();
			if (reason == "connection_lost") {
				Q_EMIT owner->error(tr("The connection was lost. Try calling again."));
			} else if (reason == "no_sound") {
				Q_EMIT owner->error(tr("The sound didn’t start on the other side. Try calling again."));
			} else if (reason == "needs_update") {
				Q_EMIT owner->error(name.isEmpty()
					? tr("Your friend needs a newer version of SZ Chat to take this call.")
					: tr("%1 needs a newer version of SZ Chat to take this call.").arg(name));
			} else if (connecting) {
				Q_EMIT owner->error(tr("Couldn’t connect. Ask your friend to open SZ Chat."));
			}
			return;
		}
		const auto incoming = type == "incoming";
		const auto outgoing = type == "outgoing";
		const auto active = type == "active";
		const auto connecting = outgoing && result.value("connecting").toBool();
		if (request == Request::Start) {
			authorized = (outgoing || active) && conversation == peer;
		} else if (request == Request::Accept) {
			authorized = active && incomingId == id() && conversation == peer;
		}
		const auto conference = result.value("conference").toBool();
		const auto host = result.value("host").toBool();
		const auto full = result.value("conference_media").toBool();
		const auto continuing = result.value("continuing").toBool();
		const auto handoff = full && conference && active && !host && continuing;
		const auto roleMatches = conference
			? groups && result.value("group_id").toString() == conversation
				&& hosting == host && (host || !result.value("host_name").toString().isEmpty())
			: !hosting && !host;
		const auto route = result.value("route").toString();
		const auto matches = id().isEmpty()
			|| (id() == incomingId && conversation == call.value("conversation_id").toString()
				&& conference == call.value("conference").toBool()
				&& full == call.value("conference_media").toBool()
				&& (!call.value("continuing").toBool() || continuing));
		const auto expected = incoming
			? request == Request::Poll && (phase() == "idle" || phase() == "incoming")
			: authorized && (active || (outgoing && phase() != "active")) && peer == conversation;
		if (!matches || !expected || incomingId.isEmpty() || conversation.isEmpty()
			|| !roleMatches || (full && (!multi || !conference))
			|| (continuing && (!handoff || phase() != "active"))
			|| (result.value("reconnecting").toBool() && !handoff)) {
			release(incomingId);
			if (incomingId != id()) release(id());
			reset();
			Q_EMIT owner->error(tr("Couldn’t connect the call. Try again."));
			return;
		}
		if (incoming && id().isEmpty()) {
			++generation;
			asking = false;
		}
		const auto lastSource = remote();
		const auto keepGallery = ChatGallery::supported(call) && ChatGallery::supported(result)
			&& call.value("continuing").toBool() == continuing
			&& !result.value("video_sources").toArray().isEmpty();
		if (!keepGallery) grid = false;
		const auto changed = call.value("video_source") != result.value("video_source")
			|| call.value("video_source_name") != result.value("video_source_name")
			|| call.value("continuing").toBool() != continuing
			|| result.value("reconnecting").toBool();
		if (!focus.isEmpty() && !offered(result, focus)) focus.clear();
		call = {};
		for (const auto field : { "state", "call_id", "conversation_id", "name", "connecting",
				"route", "transport", "bitrate", "video_ready", "video_kind",
				"conference", "host", "host_name", "group_id", "participants",
				"conference_media", "continuing", "reconnecting", "interrupted", "continuity_ready",
				"video_sources", "video_source", "video_source_name", "video_gallery",
				"video_send_codec", "video_receive_codec", "video_kbps", "video_frame_bytes",
				"video_paused", "video_probing" }) {
			if (result.contains(field)) call.insert(field, result.value(field));
		}
		if (active) {
#ifdef Q_OS_MACOS
			if (result.contains("video")) ++videoReceived;
			if (!videoWindow.isValid()) videoWindow.start();
			if (videoWindow.elapsed() >= 2000) {
				if (videoReceived || videoSent || !source.isEmpty() || viewing) {
					static const auto log = os_log_create("app.shenzhen.szchat", "call-video");
					os_log(log, "Video intervalMs=%{public}d sent=%{public}d received=%{public}d targetKbps=%{public}d paused=%{public}d udp=%{public}d bluetooth=%{public}d width=%{public}d height=%{public}d peakBytes=%{public}d keys=%{public}d",
						int(videoWindow.elapsed()), videoSent, videoReceived, result["video_kbps"].toInt(),
						int(result["video_paused"].toBool()), int(result["transport"].toString() == "udp"),
						int(route == "bluetooth" || result["transport"].toString() == "bluetooth"),
						videoWidth, videoHeight, videoPeak, videoKeys);
				}
				videoWindow.restart();
				videoSent = videoReceived = videoWidth = videoHeight = videoPeak = videoKeys = 0;
			}
#endif
			if (!media) beginMedia();
			if (!media) return;
			if (viewing && !keepGallery && (changed || remote() != lastSource || !canView()
					|| ChatGallery::supported(published) != ChatGallery::supported(call))) {
				view(false);
			}
			// The camera waits while the line is gone or the codec is missing for a moment.
			// Only an app that says it can't show video ends the sharing.
			if (source.isEmpty() || !result.value("video_refused").toBool()) {
				unsendable.invalidate();
			} else if (!unsendable.isValid()) {
				unsendable.start();
			}
			const auto allowed = !conference || hosting || full;
			if (media && !source.isEmpty()
				&& (!allowed || (unsendable.isValid() && unsendable.elapsed() > 10000))) share({});
			if (!media) return;
			if (!viewing || autoView) {
				const auto present = shouldPresentVideo();
				if (present != viewing) view(present, present);
			}
			if (!media) return;
			auto input = result;
			input["desktop_auto_view"] = autoView;
			input["desktop_text_priority"] = textPriority;
			input["desktop_group_view"] = viewing && !autoView && keepGallery;
			input["video_focus"] = focus;
			input["video_grid"] = grid;
			input["desktop_tiles"] = viewing && !autoView && ChatGallery::tiled(input);
			media->receive(input);
			if (!media) return;
		}
		// Never queue polls behind a blocked helper or burst stale audio.
		const auto wait = active ? 20 : 200;
		next.start(qMax(0, wait - int(timer.elapsed())));
		publish();
	}

	void beginMedia() {
		const auto current = media = new ChatMedia(this);
		const auto sounded = std::make_shared<bool>(false);
		connect(current, &ChatMedia::audioReady, this, [=] { *sounded = true; });
		connect(current, &ChatMedia::audioFailed, this, [=, this](QString message) {
			if (media != current) return;
			// The other person learns why it ended, unless the two had heard each other already.
			end(false, *sounded || call.value("conference").toBool() ? QString() : QString("no_sound"));
			Q_EMIT owner->error(message);
		});
		connect(current, &ChatMedia::videoFailed, this, [=, this](QString message) {
			if (media != current) return;
			share({});
			Q_EMIT owner->error(message);
		});
		connect(current, &ChatMedia::viewingFailed, this, [=, this](QString message) {
			if (media != current) return;
			videoHidden = true;
			view(false);
			Q_EMIT owner->error(message);
		});
		connect(current, &ChatMedia::sharingChanged, this, [=, this](QString kind) {
			if (media != current || kind == source) return;
			if (videoSource(kind)) {
				current->setVideo("off");
				return;
			}
			source.clear();
			Q_EMIT owner->localFrame({});
			publish();
		});
		connect(current, &ChatMedia::tileFrame, this, [=, this](QString id, QImage image) {
			if (media == current && viewing && ChatGallery::tiled(published)
					&& offered(call, id)) Q_EMIT owner->tileFrame(id, image);
		});
		connect(current, &ChatMedia::frame, this, [=, this](QImage image, QString kind, bool local) {
			if (media != current || !videoSource(kind)) return;
			if (local && kind == source) Q_EMIT owner->localFrame(image);
			if (!local && viewing && kind == remote() && (!autoView || shouldPresentVideo())) {
				Q_EMIT owner->remoteFrame(image);
			}
		});
		current->startAudio();
	}

	static bool offered(const QJsonObject &state, const QString &value, const QString &kind = {}) {
		if (value.isEmpty()) return false;
		for (const auto item : state.value("video_sources").toArray()) {
			const auto entry = item.toObject();
			if (entry.value("id").toString() == value
				&& videoSource(entry.value("kind").toString())
				&& (kind.isEmpty() || entry.value("kind").toString() == kind)) return true;
		}
		return false;
	}

	void selectSource(QString key) {
		const auto forceGrid = key == ChatGallery::Grid && ChatGallery::supported(call);
		if (forceGrid) key.clear();
		if (phase() != "active" || !call.value("conference_media").toBool()
			|| call.value("reconnecting").toBool() || (focus == key && grid == forceGrid)
			|| (!key.isEmpty() && !offered(call, key))) return;
		if (!ChatGallery::supported(call)) view(false);
		// Choosing a pin or the grid explicitly opens the group viewer.
		if (forceGrid || !key.isEmpty()) autoView = false;
		grid = forceGrid;
		focus = key;
		publish();
	}

	bool shouldPresentVideo() const {
		if (videoHidden || grid || !focus.isEmpty() || !canView()
				|| !owner->canPresentVideo || !owner->canPresentVideo()) return false;
		if (!call.value("conference").toBool()) return true;
		if (remote() != "screen") return false;
		if (!call.value("conference_media").toBool()) return true;
		auto screens = 0;
		for (const auto item : call.value("video_sources").toArray()) {
			if (item.toObject().value("kind") == "screen") ++screens;
		}
		return screens == 1;
	}

	bool canView() const {
		const auto selected = call.value("video_source").toString();
		if (call.value("conference_media").toBool()) {
			if (!offered(call, selected, remote()) || (!focus.isEmpty() && focus != selected)) return false;
		} else if (hosting || !selected.isEmpty()) return false;
		return media && !call.value("reconnecting").toBool() && source != "screen" && videoSource(remote()) && call.value("video_ready").toBool()
			&& !call.value("video_receive_codec").toString().isEmpty();
	}

	bool canSend() const {
		return media && !call.value("reconnecting").toBool()
			&& (!call.value("conference").toBool() || hosting || call.value("conference_media").toBool())
			&& call.value("video_ready").toBool()
			&& !call.value("video_send_codec").toString().isEmpty();
	}

	void share(QString kind) {
		if (!media || source == kind || (!kind.isEmpty() && !canSend())) return;
		source = kind;
		if (source == "screen") view(false);
		if (!media) return;
		Q_EMIT owner->localFrame({});
		media->setVideo(kind.isEmpty() ? "off" : kind);
		publish();
	}

	void view(bool value, bool automatic = false) {
		if (!media || viewing == value || (value && !canView())) return;
		viewing = value;
		autoView = automatic;
		if (!value && ChatGallery::supported(call)) {
			focus.clear();
			grid = false;
		}
		media->setViewing(value);
		if (!value) Q_EMIT owner->remoteFrame({});
		publish();
	}

	ChatCallEngine *owner;
	QPointer<FriendsClient> client;
	ChatMedia *media = nullptr;
	QTimer next;
	QTimer watchdog;
	QElapsedTimer timer;
	QElapsedTimer unsendable;
#ifdef Q_OS_MACOS
	QElapsedTimer videoWindow;
	int videoSent = 0;
	int videoReceived = 0;
	int videoWidth = 0;
	int videoHeight = 0;
	int videoPeak = 0;
	int videoKeys = 0;
#endif
	Request request = Request::Poll;
	QString pending;
	QString peer;
	QString over; // Why the call that just ended did.
	QString source;
	QString focus;
	QJsonObject call;
	QJsonObject published;
	quint64 generation = 0;
	bool enabled = false;
	bool groups = false;
	bool multi = false;
	bool hosting = false;
	bool asking = false;
	bool aborting = false;
	bool authorized = false;
	bool muted = false;
	bool viewing = false;
	bool autoView = false;
	bool videoHidden = false;
	bool textPriority = QSettings().value("calls/textPriority", true).toBool();
	bool grid = false;

};

ChatCallEngine::ChatCallEngine(FriendsClient *client, QObject *parent)
: QObject(parent)
, _session(std::make_unique<Session>(this, client)) {
}

ChatCallEngine::~ChatCallEngine() = default;

QJsonObject ChatCallEngine::state() const {
	return _session->published;
}

void ChatCallEngine::start(QString conversationId) {
	_session->authorize(conversationId, false);
}

void ChatCallEngine::startGroup(QString groupId) {
	_session->authorize(groupId, false, true);
}

void ChatCallEngine::answer() {
	_session->authorize(_session->call.value("conversation_id").toString(), true);
}

void ChatCallEngine::end() {
	_session->end(true);
}

void ChatCallEngine::setMuted(bool enabled) {
	if (!_session->media || _session->muted == enabled) return;
	_session->muted = enabled;
	_session->media->setMuted(enabled);
	_session->publish();
}

void ChatCallEngine::setCamera(bool enabled) {
	if (enabled || _session->source == "camera") _session->share(enabled ? "camera" : "");
}

void ChatCallEngine::setScreen(bool enabled) {
	if (enabled || _session->source == "screen") _session->share(enabled ? "screen" : "");
}

void ChatCallEngine::focusSource(QString id) {
	_session->selectSource(id);
}

void ChatCallEngine::setTextPriority(bool enabled) {
	if (_session->textPriority == enabled) return;
	_session->textPriority = enabled;
	QSettings().setValue("calls/textPriority", enabled);
	_session->publish();
}

void ChatCallEngine::setViewing(bool enabled) {
	if (_session->media) _session->videoHidden = !enabled;
	_session->view(enabled);
}
