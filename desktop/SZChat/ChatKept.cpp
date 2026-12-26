#include "ChatWindowState.h"
#include "ChatRows.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDateTime>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QJsonDocument>
#include <QtCore/QLocale>
#include <QtCore/QSaveFile>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtWidgets/QMenu>
#include <QtWidgets/QWidgetAction>

using namespace ChatUi;

namespace {

// “14:32”, or “tomorrow, 08:00”.
QString muteEnd(qint64 moment) {
	const auto when = QDateTime::fromMSecsSinceEpoch(moment);
	const auto time = QLocale().toString(when.time(), QLocale::ShortFormat);
	const auto days = QDate::currentDate().daysTo(when.date());
	return days <= 0 ? time : days == 1 ? QObject::tr("tomorrow, %1").arg(time)
		: QObject::tr("%1, %2").arg(QLocale::c().toString(when.date(), u"d MMM"_q), time);
}

}

QString ChatWindow::State::keptKey(const char *name) const {
	const auto owner = QCryptographicHash::hash(account.toUtf8(), QCryptographicHash::Sha256).toHex().left(16);
	return u"chats/"_q + QString::fromLatin1(owner) + u"/"_q + QLatin1StringView(name);
}

void ChatWindow::State::loadKept() {
	kept = {};
	sharing.clear();
	if (account.isEmpty()) return;
	const auto settings = QSettings();
	kept.pins = settings.value(keptKey("pins")).toStringList();
	leavingFolder = settings.value(keptKey("leavingFolder")).toString();
	kept.unreadFirst = settings.value(keptKey("unreadFirst")).toBool();
	sortUnreadFirst(kept.unreadFirst);
	const auto quiet = settings.value(keptKey("muted")).toStringList();
	kept.muted = QSet<QString>(quiet.cbegin(), quiet.cend());
	const auto away = settings.value(keptKey("archived")).toStringList();
	kept.archived = QSet<QString>(away.cbegin(), away.cend());
}

// Chats that were muted on this Mac alone, before the person’s other devices knew about it. Until they do, the mute stays here.
void ChatWindow::State::shareMuted() {
	if (!sharedMute || account.isEmpty() || kept.muted.isEmpty() || !obj(inbox, "removed").isEmpty()) return;
	const auto before = kept.muted;
	for (const auto &ref : before) {
		if (!sharesMute(ref)) continue;
		// One that ends by itself, from another device, doesn’t take the place of this one, which doesn’t.
		if (flag(row(ref), "muted") && !row(ref)[u"muted_until_ms"].toInteger()) {
			kept.muted.remove(ref);
			saveKept();
		} else if (!sharing.contains(ref)) {
			sharing.insert(ref);
			// Not reached this time: it is tried again after the next start.
			askQuietly(u"set_muted"_q, { { u"conversation_id"_q, ref }, { u"muted"_q, true } }, [](bool, QJsonObject) {});
		}
	}
}

void ChatWindow::State::saveKept() {
	if (account.isEmpty()) return;
	auto settings = QSettings();
	settings.setValue(keptKey("pins"), kept.pins);
	settings.setValue(keptKey("leavingFolder"), leavingFolder);
	settings.setValue(keptKey("unreadFirst"), kept.unreadFirst);
	settings.setValue(keptKey("muted"), QStringList(kept.muted.cbegin(), kept.muted.cend()));
	settings.setValue(keptKey("archived"), QStringList(kept.archived.cbegin(), kept.archived.cend()));
}

void ChatWindow::State::sortUnreadFirst(bool on) {
	kept.unreadFirst = on;
	sortButton->setAccessibleName(on ? tr("Unread chats are first") : tr("Newest chats are first"));
	sortButton->setToolTip(on ? tr("Show newest chats first") : tr("Show unread chats first"));
	setIcon(sortButton, on ? u"unreadFirst"_q : u"unread"_q, palette);
	amongUnread.clear();
	askedOlder = 0;
	olderFrom = -1;
}

void ChatWindow::State::showListAnew() {
	askedOlder = 0;
	if (!kept.unreadFirst || amongUnread.isEmpty()) return;
	amongUnread.clear();
	refreshList();
}

QJsonObject ChatWindow::State::row(const QString &ref) const {
	return ref.startsWith(u"group:"_q) ? group(ref.mid(6)) : contact(ref);
}

// Whether the person’s other devices know when this chat is muted.
bool ChatWindow::State::sharesMute(const QString &ref) const {
	return linkedRef(ref) || (ref.startsWith(u"group:"_q) ? sharedMute && !row(ref).isEmpty() : timedMute && row(ref).contains(u"muted"_q));
}

bool ChatWindow::State::muted(const QString &ref) const {
	return kept.muted.contains(ref) || (sharesMute(ref) && flag(row(ref), "muted"));
}

void ChatWindow::State::setMuted(const QString &ref, bool on, qint64 until) {
	const auto here = kept.muted.remove(ref);
	if (!sharesMute(ref)) {
		if (on) kept.muted.insert(ref);
		saveKept();
		updateBadge();
		refreshList();
		return;
	}
	if (here) {
		// The library may never have had it, and then sends no new list.
		saveKept();
		updateBadge();
		refreshList();
	}
	auto fields = QJsonObject{ { u"conversation_id"_q, ref }, { u"muted"_q, on } };
	if (on && until) fields.insert(u"until_ms"_q, until);
	const auto name = on || !folderMute ? QString() : str(folder(str(row(ref), "folder_muted")), "name");
	if (name.isEmpty()) return send(u"set_muted"_q, fields);
	send(u"set_muted"_q, fields, [=, this](bool ok, QJsonObject) {
		if (ok) notify(tr("This chat now notifies you, even while “%1” is muted.").arg(name));
	});
}

void ChatWindow::State::muteWithFolder(const QString &ref) {
	send(u"set_muted"_q, { { u"conversation_id"_q, ref }, { u"muted"_q, false }, { u"with_folder"_q, true } });
}

void ChatWindow::State::muteLike(QMenu *menu, const QString &ref) {
	const auto data = row(ref);
	const auto name = folderMute && flag(data, "always_notify") ? str(folder(str(data, "folder_muted")), "name") : QString();
	if (name.isEmpty()) return;
	menu->addAction(tr("With “%1”").arg(QString(name).replace(u'&', u"&&"_q)), this, [=, this] { muteWithFolder(ref); })
		->setObjectName(u"muteWithFolder"_q);
}

void ChatWindow::State::setFolderMuted(const QString &folder, bool on, qint64 until) {
	auto fields = QJsonObject{ { u"folder_id"_q, folder }, { u"muted"_q, on } };
	if (on && until) fields.insert(u"until_ms"_q, until);
	askQuietly(u"set_folder_muted"_q, fields, [=, this](bool ok, QJsonObject) {
		if (ok) return loadFolders();
		notify(on ? tr("Couldn’t mute this folder. Try again.") : tr("Couldn’t unmute this folder. Try again."));
	});
}

QString ChatWindow::State::folderMuteWords(const QJsonObject &data) const {
	if (!folderMute) return {};
	if (const auto outer = str(folder(str(data, "muted_in")), "name"); !outer.isEmpty()) return tr("Muted with “%1”").arg(outer);
	if (!flag(data, "muted")) return {};
	const auto until = data[u"muted_until_ms"].toInteger();
	return until ? tr("Muted until %1").arg(muteEnd(until)) : tr("Muted");
}

void ChatWindow::State::folderMuteMenu(QMenu *menu, const QString &key, QPoint position) {
	if (!folderMute) return;
	const auto data = folder(key);
	if (const auto outer = str(data, "muted_in"); !folder(outer).isEmpty()) {
		menu->addAction(folderMuteWords(data).replace(u'&', u"&&"_q), this, [=, this] { folderOptions(outer, position); });
		return;
	}
	if (flag(data, "muted")) {
		menu->addAction(tr("Unmute"), this, [=, this] { setFolderMuted(key, false); });
		return;
	}
	const auto times = menu->addMenu(tr("Mute"));
	times->setObjectName(u"muteMenu"_q);
	muteTimes(times, [=, this](qint64 until) { setFolderMuted(key, true, until); });
	auto words = QStringList();
	if (std::ranges::any_of(folderState[u"folders"_q].toArray(), [&](const QJsonValue &value) { return parentOf(value[u"id"].toString()) == key; })) {
		words.append(tr("This includes the folders inside it."));
	}
	words.append(tr("Chats you add later are muted too."));
	if (const auto loud = loudChats(key)) {
		words.append(loud == 1
			? tr("1 of its chats will still notify you, because it is also in a folder that isn’t muted or is set to always notify.")
			: tr("%1 of its chats will still notify you, because they are also in a folder that isn’t muted or are set to always notify.").arg(loud));
	}
	const auto note = label(words.join(u' '), u"meta"_q, true);
	note->setObjectName(u"muteNote"_q);
	note->setContentsMargins(st::inset, 0, st::inset, st::gap);
	note->setFixedWidth(st::sideMin);
	const auto line = new QWidgetAction(times);
	line->setDefaultWidget(note);
	times->addAction(line);
}

void ChatWindow::State::muteTimes(QMenu *menu, std::function<void(qint64)> done) {
	const auto morning = QDateTime(QDate::currentDate().addDays(1), QTime(8, 0)).toMSecsSinceEpoch();
	const auto add = [&](const QString &text, const char *name, std::function<qint64()> until) {
		menu->addAction(text, this, [=] { done(until()); })->setObjectName(QLatin1StringView(name));
	};
	const auto after = [](int hours) { return [=] { return QDateTime::currentMSecsSinceEpoch() + hours * qint64(3600000); }; };
	add(tr("For 1 hour"), "muteHour", after(1));
	add(tr("For 8 hours"), "muteHours", after(8));
	add(tr("Until %1").arg(muteEnd(morning)), "muteMorning", [=] { return morning; });
	add(tr("Always"), "muteAlways", [] { return qint64(); });
}

// From a button: at once where it can’t end by itself, or else it asks for how long.
void ChatWindow::State::muteAt(QWidget *button, const QStringList &refs, std::function<void()> then) {
	const auto mute = [=, this](qint64 until) {
		for (const auto &ref : refs) {
			// One that only this device mutes can’t end by itself. It is left out rather than muted for good.
			if (!muted(ref) && (!until || sharesMute(ref))) setMuted(ref, true, until);
		}
		if (then) then();
	};
	if (!std::ranges::any_of(refs, [this](const QString &ref) { return timedMute && sharesMute(ref); })) return mute(0);
	const auto menu = new QMenu(w);
	menu->setObjectName(u"muteMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	if (refs.size() == 1) muteLike(menu, refs.first());
	muteTimes(menu, mute);
	menu->popup(button->mapToGlobal(QPoint(0, button->height())));
}

// What isn’t clear from “Unmute” alone.
QString ChatWindow::State::muteWords(const QString &ref) const {
	const auto data = row(ref);
	const auto name = folderMute ? str(folder(str(data, "folder_muted")), "name") : QString();
	if (!name.isEmpty() && !flag(data, "muted_itself")) {
		if (flag(data, "always_notify")) return tr("Always notifies");
		if (flag(data, "muted")) return tr("Muted with “%1”").arg(name);
	}
	const auto until = data[u"muted_until_ms"].toInteger();
	return muted(ref) && until ? tr("Muted until %1").arg(muteEnd(until)) : QString();
}

void ChatWindow::State::setArchived(const QString &ref, bool on) {
	if (on) kept.archived.insert(ref);
	else kept.archived.remove(ref);
	saveKept();
	refreshList();
}

void ChatWindow::State::chatMenu(const QString &ref, QPoint position) {
	if (!online || ref.isEmpty()) return;
	const auto menu = new QMenu(w);
	menu->setObjectName(u"chatFolderMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	const auto pinned = kept.pins.contains(ref);
	menu->addAction(pinned ? tr("Unpin") : tr("Pin to top"), this, [=, this] {
		if (!kept.pins.removeOne(ref)) kept.pins.prepend(ref);
		saveKept();
		refreshList();
	});
	const auto quiet = muted(ref);
	if (quiet || !timedMute || !sharesMute(ref)) {
		menu->addAction(quiet ? tr("Unmute") : tr("Mute"), this, [=, this] { setMuted(ref, !quiet); });
	} else {
		const auto times = menu->addMenu(tr("Mute"));
		times->setObjectName(u"muteMenu"_q);
		muteLike(times, ref);
		muteTimes(times, [=, this](qint64 until) { setMuted(ref, true, until); });
	}
	const auto away = kept.archived.contains(ref);
	menu->addAction(away ? tr("Unarchive") : tr("Archive"), this, [=, this] { setArchived(ref, !away); });
	const auto data = row(ref);
	if (flag(data, "unread") || data[u"unread_count"].toInt() > 0) {
		menu->addAction(tr("Mark as read"), this, [=, this] { readAlert(Alert{ 0, ref }); });
	}
	if (supportsFolders) folderMenu(menu, ref);
	menu->addSeparator();
	menu->addAction(tr("Select"), this, [=, this] { choose(ref); });
	if (ref.startsWith(u"channel:"_q)) {
		menu->addAction(tr("Remove from chats…"), this, [=, this] { removeChannel(ref); });
	} else if (deletable(ref)) {
		menu->addAction(tr("Delete chat…"), this, [=, this] { deleteChat(ref); });
	}
	menu->popup(position);
}

bool ChatWindow::State::deletable(const QString &ref) const {
	if (ref.isEmpty() || ref.startsWith(u"channel:"_q)) return false;
	const auto data = row(ref);
	if (!ref.startsWith(u"group:"_q)) return ref != u"you" && !data.isEmpty() && !pending(data);
	return deletes && str(data, "state") != u"invited" && data[u"features"].toArray().contains(u"delete"_q);
}

void ChatWindow::State::deleteChat(const QString &ref) {
	const auto data = row(ref);
	const auto name = str(data, "title");
	const auto ours = ref.startsWith(u"group:"_q);
	const auto question = deleteQuestion(name, ref, ours || flag(data, "group"));
	if (!confirm(question.first, question.second, tr("Delete"))) return;
	forgetChat(ref);
}

std::pair<QString, QString> ChatWindow::State::deleteQuestion(const QString &name, const QString &ref, bool together) const {
	const auto text = ref.startsWith(u"group:"_q) ? tr("The messages are deleted on your devices. The others keep their copies.")
			+ (str(row(ref), "state") == u"active" ? u"\n\n"_q + tr("You stay in the group, and the chat comes back when somebody writes.") : QString())
		: linkedRef(ref) ? tr("The messages are deleted on your devices. The others keep their copies.")
			+ u"\n\n"_q + tr("It comes back when somebody writes.")
		: tr("The messages are deleted on your devices. %1 keeps their copy, and anything you sent that is still waiting to go won’t be sent.").arg(name)
			+ u"\n\n"_q + tr("%1 stays in your contacts.").arg(name);
	return { together ? tr("Delete the chat “%1”?").arg(name) : tr("Delete your chat with %1?").arg(name), text };
}

void ChatWindow::State::forgetChat(const QString &ref) {
	send(u"delete_history"_q, {{ u"conversation_id"_q, ref }}, [=, this](bool ok, QJsonObject) {
		if (ok) dropChat(ref);
	});
}

// Its messages are deleted. What only this app keeps of it goes too.
void ChatWindow::State::dropChat(const QString &ref) {
	if (openRef() == ref || (pages->currentWidget() == info.page && info.ref == ref)) closeConversation();
	kept.pins.removeAll(ref);
	kept.archived.remove(ref);
	saveKept();
	drafts.remove(ref.startsWith(u"group:"_q) ? u"g/"_q + ref.mid(6) : u"p/"_q + ref);
	saveDrafts();
	clearAlerts(ref);
	refreshList();
}

// What was written and not sent, for this user of the Mac only.
static QString draftsFile(const QString &owner) {
#ifdef SZCHAT_LOCAL_ONLY
	const auto app = u"/SZChat-Local/Drafts"_q;
#else
	const auto app = u"/SZChat/Drafts"_q;
#endif
	const auto name = QCryptographicHash::hash(owner.toUtf8(), QCryptographicHash::Sha256).toHex().left(32);
	return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + app
		+ u"/"_q + QString::fromLatin1(name) + u".json"_q;
}

// Pasted pictures are kept beside the drafts. Only their place within that folder is written down, so that the drafts
// survive when the folder itself moves.
static QString keptPath(QString path, bool saving) {
#ifdef Q_OS_WIN
	const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation) + u'/';
	const auto sign = u"local:"_q;
	if (saving && path.startsWith(base, Qt::CaseInsensitive)) return sign + path.mid(base.size());
	if (!saving && path.startsWith(sign)) return base + path.mid(sign.size());
#endif
	return path;
}

void ChatWindow::State::loadDrafts() {
	savedDrafts.clear();
	if (!draftTimer.isSingleShot()) {
		draftTimer.setSingleShot(true);
		draftTimer.setInterval(500);
		connect(&draftTimer, &QTimer::timeout, this, &State::saveDrafts);
#ifdef Q_OS_WIN
		// Signing out of Windows ends the app without closing the window first.
		connect(QCoreApplication::instance(), &QCoreApplication::aboutToQuit, this, &State::saveDrafts);
#endif
	}
	auto file = QFile(draftsFile(draftAccount));
	if (draftAccount.isEmpty() || !file.open(QIODevice::ReadOnly)) return;
	savedDrafts = file.readAll();
	const auto all = QJsonDocument::fromJson(savedDrafts).object();
	for (auto it = all.begin(); it != all.end(); ++it) {
		if (drafts.contains(it.key())) continue;
		const auto data = it.value().toObject();
		auto draft = Draft();
		draft.text = str(data, "text");
		draft.nonce = str(data, "token");
		draft.quote = obj(data, "quote");
		draft.mentions = data[u"mentions"].toArray();
		const auto own = obj(data, "own");
		draft.own = str(own, "text");
		draft.ownTo = str(own, "to");
		draft.doubtful = flag(own, "uncertain");
		for (const auto path : data[u"files"].toArray()) draft.paths.append(keptPath(path.toString(), false));
		// Up to version 44 a channel had a place of its own.
		const auto old = it.key().startsWith(u"c/"_q);
		drafts.insert(old ? u"p/channel:"_q + it.key().mid(2) : it.key(), draft);
	}
	if (!draftKey.isEmpty()) showDraft(draftKey);
}

void ChatWindow::State::saveDrafts() {
	draftTimer.stop();
	if (draftAccount.isEmpty()) return;
	auto all = QJsonObject();
	for (auto it = drafts.cbegin(); it != drafts.cend(); ++it) {
		const auto &draft = it.value();
		if (!draft.editing.isEmpty() || (draft.text.isEmpty() && draft.paths.isEmpty())) continue;
		auto files = QJsonArray();
		for (const auto &path : draft.paths) files.append(keptPath(path, true));
		auto row = QJsonObject{ { u"text"_q, draft.text }, { u"token"_q, draft.nonce },
			{ u"quote"_q, draft.quote }, { u"files"_q, files }, { u"mentions"_q, draft.mentions } };
		if (!draft.own.isEmpty()) {
			row.insert(u"own"_q, QJsonObject{ { u"text"_q, draft.own }, { u"to"_q, draft.ownTo }, { u"uncertain"_q, draft.doubtful } });
		}
		all.insert(it.key(), row);
	}
	const auto bytes = all.isEmpty() ? QByteArray() : QJsonDocument(all).toJson(QJsonDocument::Compact);
	if (bytes == savedDrafts) return;
	const auto path = draftsFile(draftAccount);
	if (bytes.isEmpty()) {
		if (QFile::remove(path) || !QFile::exists(path)) savedDrafts.clear();
		return;
	}
	const auto folder = QFileInfo(path).absolutePath();
	const auto owner = QFileDevice::ReadOwner | QFileDevice::WriteOwner;
	if (!QDir().mkpath(folder)) return;
	QFile::setPermissions(folder, owner | QFileDevice::ExeOwner);
	auto file = QSaveFile(path);
	if (!file.open(QIODevice::WriteOnly)) return;
	file.setPermissions(owner);
	if (file.write(bytes) == bytes.size() && file.commit()) savedDrafts = bytes;
}
