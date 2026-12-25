#include "ChatWindowState.h"
#include "ChatTranslator.h"

#include <QtCore/QUrl>
#include <QtGui/QDesktopServices>
#include <QtWidgets/QMenu>

using namespace ChatUi;

// What this Mac has downloaded to translate and to write down voice messages, and how to get more of it or less.
void ChatWindow::State::languagesPage() {
	if (!online || dialog || (!currentCall.isEmpty() && !compact)) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"languagesDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Languages on this Mac"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(tr("SZ Chat downloads a language only when you choose it."), u"meta"_q, true));
	const auto fit = [=] {
		box->activate();
		popup->adjustSize();
	};

	if (translation.supported && ChatTranslator::offered()) {
		box->addSpacing(st::gap);
		box->addWidget(label(tr("Translating messages"), u"section"_q));
		const auto here = label(tr("Looking…"), u"name"_q, true);
		here->setObjectName(u"translatedLanguages"_q);
		box->addWidget(here);
		box->addWidget(label(tr("To download or remove one, open System Settings and click Translation Languages."), u"meta"_q, true));
		box->addWidget(control(u"openLanguageSettings"_q, tr("Open System Settings"), [] {
			QDesktopServices::openUrl(QUrl(u"x-apple.systempreferences:com.apple.Localization-Settings.extension"_q));
		}), 0, Qt::AlignLeft);
		const auto guard = QPointer<QLabel>(here);
		askQuietly(u"translate_state"_q, {}, [=](bool ok, QJsonObject now) {
			if (!guard) return;
			if (!ok) return here->setText(tr("Couldn’t look this up. Close this and try again."));
			auto known = QStringList();
			for (const auto value : now[u"languages"].toArray()) known.append(value.toString());
			const auto to = str(now, "to").isEmpty() ? ownLanguage(known) : str(now, "to");
			ChatTranslator::ready(known, to, [=](QStringList ready) {
				if (!guard) return;
				auto names = QStringList();
				for (const auto &code : ready) names.append(fullLanguage(code));
				here->setText(names.isEmpty() ? tr("None yet") : tr("%1 into %2").arg(names.join(u", "_q), fullLanguage(to)));
				fit();
			});
		});
	}

	if (voiceText.supported) {
		box->addSpacing(st::gap);
		box->addWidget(label(tr("Text of voice messages"), u"section"_q));
		const auto list = new QWidget();
		list->setObjectName(u"voiceLanguages"_q);
		const auto lines = new QVBoxLayout(list);
		lines->setContentsMargins(0, 0, 0, 0);
		lines->setSpacing(st::unit);
		box->addWidget(list);
		showVoiceLanguages(list, fit);
	}

	box->addSpacing(st::gap);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto close = button(tr("Done"), u"closeLanguages"_q, u"primary"_q);
	close->setDefault(true);
	connect(close, &QPushButton::clicked, popup, &QDialog::accept);
	foot->addWidget(close);
	box->addLayout(foot);
	popup->show();
}

void ChatWindow::State::showVoiceLanguages(QWidget *list, std::function<void()> fit) {
	const auto guard = QPointer<QWidget>(list);
	ChatListener::languages([=, this](ChatListener::Languages known) {
		if (!guard) return;
		clear(list->layout());
		const auto lines = static_cast<QVBoxLayout*>(list->layout());
		const auto again = [=, this] { if (guard) showVoiceLanguages(list, fit); };
		const auto line = [=](const QString &language) {
			const auto across = new QHBoxLayout();
			across->addWidget(label(fullLanguage(language), u"name"_q), 1);
			lines->addLayout(across);
			return across;
		};
		const auto coming = voiceText.fetching.values();
		for (const auto &language : known.installed) {
			if (coming.contains(language)) continue;
			const auto across = line(language);
			if (known.removable.contains(language)) {
				across->addWidget(control(u"removeLanguage-"_q + language, tr("Remove"), [=, this] {
					const auto name = fullLanguage(language);
					if (!confirm(tr("Remove %1?").arg(name), tr("To write down voice messages in this language again, you’ll have to download it again."), tr("Remove"))
						|| !guard) return;
					ChatListener::remove(language, [=, this](bool ok) {
						if (!guard) return;
						if (!ok) notify(tr("Couldn’t remove %1. Try again.").arg(name));
						again();
					});
				}));
			} else {
				// Its space isn’t SZ Chat’s to free.
				across->addWidget(label(tr("macOS deletes it when no app needs it"), u"meta"_q));
			}
		}
		for (const auto &language : coming) {
			const auto across = line(language);
			across->addWidget(label(tr("Downloading…"), u"meta"_q));
			across->addWidget(control(u"stopLanguage-"_q + language, tr("Cancel"), [=, this] {
				for (const auto &key : voiceText.fetching.keys(language)) {
					voiceText.fetching.remove(key);
					showVoiceStage(key, {});
				}
				ChatListener::stopFetching(language);
				again();
			}));
		}
		if (known.installed.isEmpty() && coming.isEmpty()) lines->addWidget(label(tr("None yet"), u"name"_q));
		auto others = known.supported;
		others.removeIf([&](const QString &language) { return known.installed.contains(language) || coming.contains(language); });
		if (!others.isEmpty()) {
			lines->addWidget(control(u"addLanguage"_q, tr("Download a language…"), [=, this] {
				const auto menu = new QMenu(w);
				menu->setObjectName(u"addLanguageMenu"_q);
				menu->setAttribute(Qt::WA_DeleteOnClose);
				for (const auto &language : others) {
					menu->addAction(fullLanguage(language), list, [=, this] {
						if (!wantsVoiceLanguage(language, known.costly) || !guard) return;
						// Goes on when this page is closed.
						const auto key = u"page:"_q + language;
						voiceText.fetching.insert(key, language);
						ChatListener::fetch(language, [=, this, state = QPointer<State>(this)](bool ok) {
							if (!state || voiceText.fetching.take(key).isEmpty()) return;
							if (!ok) notify(tr("Couldn’t download %1. Try again.").arg(fullLanguage(language)));
							again();
						});
						again();
					});
				}
				menu->popup(QCursor::pos());
			}), 0, Qt::AlignLeft);
		}
		fit();
	});
}
