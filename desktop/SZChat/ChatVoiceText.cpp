#include "ChatWindowState.h"
#include "ChatListener.h"

#include <QtGui/QCursor>
#include <QtWidgets/QMenu>

using namespace ChatUi;

#ifndef Q_OS_MACOS
namespace ChatListener {

bool offered() {
	return false;
}

void languages(std::function<void(QStringList, QStringList)> done) {
	done({}, {});
}

void write(const QString &, const QString &, std::function<void(Heard, QString, QString)> done) {
	done(Heard::Failed, {}, {});
}

void fetch(const QString &, std::function<void(bool)> done) {
	done(false);
}

void stopFetching(const QString &) {
}

}
#endif

// What the person taps under a voice message.
void ChatWindow::State::voiceTextAction(const QJsonObject &item, const QString &command) {
	const auto key = itemKey(item);
	const auto place = VoicePlace{ id, key, filePath(item) };
	if (command == u"voice_hide"_q) return keepVoiceText(place, {}, {});
	if (command == u"voice_stop"_q) {
		ChatListener::stopFetching(voiceText.fetching.take(key));
		return showVoiceStage(key, {});
	}
	const auto guard = QPointer<State>(this);
	ChatListener::languages([=, this](QStringList installed, QStringList supported) {
		if (!guard || id != place.chat) return;
		if (command == u"voice_write"_q && !installed.isEmpty()) return writeVoiceText(place, {});
		chooseVoiceLanguage(place, installed, supported);
	});
}

void ChatWindow::State::chooseVoiceLanguage(const VoicePlace &place, const QStringList &installed, const QStringList &supported) {
	const auto menu = new QMenu(w);
	menu->setObjectName(u"voiceLanguageMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	menu->addAction(tr("Which language is spoken?"))->setEnabled(false);
	menu->addSeparator();
	for (const auto &language : supported) {
		const auto here = installed.contains(language);
		const auto name = fullLanguage(language);
		menu->addAction(here ? name : tr("%1 (download)…").arg(name), this, [=, this] {
			if (here) return writeVoiceText(place, language);
			const auto guard = QPointer<State>(this);
			const auto agreed = confirm(tr("Download %1?").arg(name), tr("Your Mac downloads this language from Apple once. It can take several "
				"hundred megabytes. After that, voice messages in it are written down here, without the internet."), tr("Download"));
			if (guard && agreed) fetchVoiceLanguage(place, language);
		});
	}
	menu->popup(QCursor::pos());
}

void ChatWindow::State::fetchVoiceLanguage(const VoicePlace &place, const QString &language) {
	voiceText.fetching.insert(place.key, language);
	showVoiceStage(place.key, u"getting"_q);
	ChatListener::fetch(language, [=, this, guard = QPointer<State>(this)](bool ok) {
		// Not if the person stopped it or began something else.
		if (!guard || voiceText.fetching.value(place.key) != language) return;
		voiceText.fetching.remove(place.key);
		if (ok) writeVoiceText(place, language);
		else showVoiceStage(place.key, u"language"_q);
	});
}

void ChatWindow::State::writeVoiceText(const VoicePlace &place, const QString &language) {
	if (voiceText.stages.value(place.key) == u"writing"_q) return;
	showVoiceStage(place.key, u"writing"_q);
	ChatListener::write(place.path, language, [=, this, guard = QPointer<State>(this)](
			ChatListener::Heard heard, QString text, QString spoken) {
		if (!guard) return;
		if (heard == ChatListener::Heard::Words) return keepVoiceText(place, text, spoken);
		showVoiceStage(place.key, heard == ChatListener::Heard::Nothing ? u"nothing"_q : u"failed"_q);
	});
}

// The library keeps the words with the message. Without any, it forgets them.
void ChatWindow::State::keepVoiceText(const VoicePlace &place, const QString &text, const QString &language) {
	const auto failed = text.isEmpty() ? QString() : u"failed"_q;
	if (!online) return showVoiceStage(place.key, failed);
	askQuietly(u"voice_text"_q, { { u"conversation_id"_q, place.chat }, { u"item_id"_q, place.key },
		{ u"text"_q, text }, { u"language"_q, language } }, [=, this](bool ok, QJsonObject) {
		showVoiceStage(place.key, ok ? QString() : failed);
	});
}

void ChatWindow::State::showVoiceStage(const QString &key, const QString &stage) {
	if (stage.isEmpty()) voiceText.stages.remove(key);
	else voiceText.stages.insert(key, stage);
	if (!itemWith(key).isEmpty()) refreshThread();
}
