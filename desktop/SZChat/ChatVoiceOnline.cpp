#include "ChatFind.h"
#include "ChatModels.h"
#include "ChatWindowState.h"

#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonDocument>
#include <QtCore/QSettings>
#include <QtGui/QCursor>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>
#include <QtWidgets/QDialog>

using namespace ChatUi;

// The text of voice messages on a computer that can’t write it down by itself: with the person’s own OpenRouter key,
// one recording at a time, and only after they said yes to it.
namespace {

constexpr auto kModel = "openai/whisper-large-v3";
constexpr auto kLargest = 18 * 1024 * 1024; // The recording alone. The service takes 25 MB with everything around it.
constexpr auto kReply = 2 * 1024 * 1024;
constexpr auto kLongest = 20000; // The library keeps no longer text.
constexpr auto kAgreed = "voiceTextOnline";

// The library’s codes, and how the service calls each of them.
struct Spoken {
	const char *code;
	const char *name;
};
constexpr Spoken kSpoken[] = {
	{ "en", "english" }, { "zh-Hans", "chinese" }, { "fr", "french" }, { "de", "german" }, { "es", "spanish" },
	{ "it", "italian" }, { "pt", "portuguese" }, { "nl", "dutch" }, { "ja", "japanese" }, { "ko", "korean" },
	{ "ru", "russian" }, { "vi", "vietnamese" }, { "th", "thai" }, { "ar", "arabic" }, { "hi", "hindi" },
};

// Empty where the library has to look at the words: for Chinese the script isn’t known, and it knows only some languages.
QString codeOf(const QString &said) {
	const auto name = said.trimmed().toLower();
	for (const auto &one : kSpoken) {
		const auto code = QString::fromLatin1(one.code);
		if (!code.startsWith(u"zh") && (name == code || name == QLatin1StringView(one.name))) return code;
	}
	return {};
}

QString formatOf(const QString &path) {
	const auto suffix = QFileInfo(path).suffix().toLower();
	if (suffix == u"opus" || suffix == u"oga") return u"ogg"_q;
	return QStringList{ u"m4a"_q, u"mp3"_q, u"wav"_q, u"ogg"_q, u"webm"_q, u"aac"_q, u"flac"_q }.contains(suffix) ? suffix : QString();
}

// It was paid for: rather most of the words than none.
QString fitting(const QString &text) {
	if (text.size() <= kLongest) return text;
	auto end = text.lastIndexOf(u' ', kLongest - 2);
	if (end < kLongest / 2) end = kLongest - 2;
	if (text[end - 1].isHighSurrogate()) --end;
	return text.left(end) + QChar(0x2026);
}

// Where nobody speaks, the model makes something up. It says itself how sure it is that there was nothing.
bool onlySilence(const QJsonObject &answer) {
	const auto parts = answer[u"segments"].toArray();
	for (const auto value : parts) {
		if (value.toObject()[u"no_speech_prob"].toDouble() < 0.6) return false;
	}
	return !parts.isEmpty();
}

}

void ChatWindow::State::hearOnline(const VoicePlace &place, const QString &language) {
	if (voiceText.stages.value(place.key) == u"writing"_q) return;
	if (account != place.owner) return;
	if (!QSettings().value(keptKey(kAgreed)).toBool()) {
		const auto guard = QPointer<State>(this);
		const auto agreed = confirm(tr("Show voice messages as text?"),
			tr("SZ Chat can’t do this on your computer alone. It can send the recording to OpenRouter, an online service where you "
				"need an account of your own. OpenRouter passes it to a company that writes down what is said. We ask them not to keep it.")
				+ u"\n\n"_q + tr("It uses your OpenRouter credit, usually less than a cent a minute.")
				+ u"\n\n"_q + tr("Only voice messages where you click “Show text” are sent. You won’t be asked again."),
			tr("Show text"));
		if (!guard || !agreed || account != place.owner) return;
		QSettings().setValue(keptKey(kAgreed), true);
	}
	withKey(w, [=, this](QString key) { sendRecording(place, language, key); });
}

void ChatWindow::State::chooseSpoken(const VoicePlace &place) {
	auto choices = QList<Choice>();
	for (const auto &one : kSpoken) {
		const auto code = QString::fromLatin1(one.code);
		choices.append({ code, spokenLanguage(code) });
	}
	pickFrom(w, QCursor::pos(), st::sideMin, choices, [=, this](QString language) { hearOnline(place, language); },
		tr("Which language is spoken?"));
}

void ChatWindow::State::sendRecording(const VoicePlace &place, const QString &language, const QString &key) {
	// Another profile meanwhile: its key isn’t used for this recording, and nothing of this one is shown there.
	if (account != place.owner) return;
	auto file = QFile(place.path);
	const auto format = formatOf(place.path);
	if (format.isEmpty()) return notify(tr("SZ Chat can’t write down this kind of recording."));
	if (file.size() > kLargest) return notify(tr("This voice message is too long to write down."));
	const auto sound = file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
	if (sound.isEmpty()) return showVoiceStage(place.key, u"failed"_q);
	const auto detailed = !voiceText.plain;
	auto body = QJsonObject{
		{ u"model"_q, QString::fromLatin1(kModel) },
		{ u"input_audio"_q, QJsonObject{ { u"data"_q, QString::fromLatin1(sound.toBase64()) }, { u"format"_q, format } } },
		{ u"response_format"_q, detailed ? u"verbose_json"_q : u"json"_q },
		{ u"provider"_q, QJsonObject{ { u"data_collection"_q, u"deny"_q }, { u"zdr"_q, true } } },
	};
	if (!language.isEmpty()) body.insert(u"language"_q, language.section(u'-', 0, 0));
	showVoiceStage(place.key, u"writing"_q);
	const auto finished = [=, this](int status, const QByteArray &bytes) {
		if (account != place.owner) {
			voiceText.stages.remove(place.key);
			return;
		}
		if (status == 200) {
			const auto answer = QJsonDocument::fromJson(bytes).object();
			const auto text = str(answer, "text").trimmed();
			if (!answer[u"text"].isString()) return showVoiceStage(place.key, u"failed"_q);
			if (text.isEmpty() || onlySilence(answer)) return showVoiceStage(place.key, u"nothing"_q);
			return keepVoiceText(place, fitting(text), codeOf(language.isEmpty() ? str(answer, "language") : language));
		}
		// Not every company offers the detailed answer. Nothing was written down or paid yet.
		if (status == 400 && detailed) {
			voiceText.plain = true;
			return sendRecording(place, language, key);
		}
		showVoiceStage(place.key, u"failed"_q);
		if (status == 401) {
			if (!w->findChild<QDialog*>(u"keyDialog"_q)) askKey(w, [=, this](QString entered) { sendRecording(place, language, entered); });
		} else if (status == 402) {
			notify(tr("Your OpenRouter credit is used up."));
		} else if (!status) {
			notify(tr("Couldn’t reach OpenRouter. Check your internet connection."));
		}
	};
	const auto bytes = QJsonDocument(body).toJson(QJsonDocument::Compact);
#ifdef SZCHAT_LOCAL_ONLY
	w->setProperty("voiceTestBody", bytes);
	const auto status = w->property("voiceTestStatus").toInt();
	const auto answer = w->property("voiceTestResponse").toByteArray();
	QTimer::singleShot(0, this, [=] { finished(status ? status : 200, answer); });
#else
	if (!translation.network) translation.network = new QNetworkAccessManager(this);
	auto http = plainRequest(u"https://openrouter.ai/api/v1/audio/transcriptions"_q);
	http.setTransferTimeout(120000);
	http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
	http.setRawHeader("Authorization", QByteArray("Bearer ") + key.toUtf8());
	const auto reply = translation.network->post(http, bytes);
	connect(reply, &QNetworkReply::readyRead, this, [reply] {
		if (reply->bytesAvailable() > kReply) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=] {
		reply->deleteLater();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		const auto fine = status == 200 && reply->error() == QNetworkReply::NoError;
		finished(status == 200 && !fine ? 500 : status, fine ? reply->readAll() : QByteArray());
	});
#endif
}
