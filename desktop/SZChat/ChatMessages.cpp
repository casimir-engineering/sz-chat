#include "ChatWindowState.h"
#include "ChatRows.h"
#include "ChatPreview.h"
#include "ChatWords.h"

#include <QtCore/QFileInfo>
#include <QtCore/QRegularExpression>
#include <QtCore/QStandardPaths>
#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QListWidget>

#include <memory>

using namespace ChatUi;

bool ChatWindow::State::can(const char *feature) const {
	const auto name = QString::fromLatin1(feature);
	const auto listed = conversation[u"features"].toArray().contains(name);
	if (linkedChat() || listed) return listed;
	if (name == u"quote" || name == u"send") return true;
	if (name == u"file" || name == u"photo" || name == u"voice") return !grouped && !id.isEmpty();
	return name == u"members" && grouped;
}

QString ChatWindow::State::itemKey(const QJsonObject &item) const {
	return str(item, grouped ? "history_id" : "item_id");
}

QJsonArray ChatWindow::State::shownItems() const {
	return conversation[grouped ? u"messages"_q : u"items"_q].toArray();
}

QJsonObject ChatWindow::State::itemWith(const QString &key) const {
	for (const auto value : shownItems()) {
		const auto item = value.toObject();
		if (!key.isEmpty() && itemKey(item) == key) return grouped ? groupItem(item) : item;
	}
	return {};
}

void ChatWindow::State::pick(const QString &key) {
	if (key.isEmpty()) return;
	if (!picked.keys.removeOne(key)) picked.keys.append(key);
	refreshThread();
	thread->setFocus();
}

// The photos of an album at once.
void ChatWindow::State::pickAll(const QStringList &keys) {
	const auto all = std::all_of(keys.begin(), keys.end(), [this](const QString &key) { return picked.keys.contains(key); });
	for (const auto &key : keys) {
		if (all) picked.keys.removeOne(key);
		else if (!picked.keys.contains(key)) picked.keys.append(key);
	}
	refreshThread();
	thread->setFocus();
}

void ChatWindow::State::stopPicking() {
	picked.keys.clear();
	refreshThread();
	if (composerBar->isVisible()) composer->setFocus();
}

void ChatWindow::State::copyItems(const QStringList &keys) {
	auto lines = QStringList();
	for (const auto value : shownItems()) {
		const auto key = itemKey(value.toObject());
		if (!keys.contains(key)) continue;
		const auto item = itemWith(key);
		const auto text = quoted(item).body;
		if (keys.size() > 1) {
			const auto mine = str(item, "direction") == u"out";
			auto who = mine ? tr("You") : str(item, "sender");
			if (who.isEmpty()) who = title->text();
			lines.append(who + u": "_q + ChatWords::plain(plainText(item)));
		} else if (!text.isEmpty()) {
			lines.append(ChatWords::plain(text));
		} else if (const auto image = ChatPreview::picture(filePath(item)); !image.isNull()) {
			QApplication::clipboard()->setImage(image);
			return;
		}
	}
	if (lines.isEmpty()) return;
	QApplication::clipboard()->setText(lines.join(u'\n'));
	if (!picked.keys.isEmpty()) stopPicking();
}

// The photos of the open chat that are here. The one with this key counts too while only its small copy is.
ChatWindow::State::Photos ChatWindow::State::photosHere(const QString &key, const QString &little) {
	auto result = Photos();
	for (const auto value : shownItems()) {
		const auto one = itemKey(value.toObject());
		const auto item = itemWith(one);
		const auto each = !key.isEmpty() && one == key ? little : filePath(item);
		if (!ChatPreview::isPicture(QFileInfo(each).suffix()) && each != little) continue;
		if (each.isEmpty()) continue;
		result.paths.append(each);
		result.items->insert(each, item);
	}
	const auto items = result.items;
	result.choices = {
		{ u"savePhoto"_q, tr("Save as…"), [=, this](QDialog *over, const QString &shown) { saveFile(items->value(shown), over); } },
		{ u"sharePhoto"_q, tr("Share…"), [=, this](QDialog *over, const QString &shown) {
			if (!ChatPreview::share(over, shown)) notify(tr("This file is no longer on this Mac."));
		} },
		{ u"forwardPhoto"_q, tr("Forward…"), [=, this, chat = id](QDialog *over, const QString &shown) {
			// The photo can stay open while the person goes on to another chat.
			if (chat != id) return notify(tr("Open the photo’s chat again to forward it."));
			over->close();
			forward({ itemKey(items->value(shown)) });
		} },
	};
	if (stickers.supported) {
		const auto of = [=, this](const QString &shown) {
			const auto now = itemWith(itemKey(items->value(shown)));
			return now.isEmpty() ? items->value(shown) : now;
		};
		result.choices.append({ u"stickerPhoto"_q, tr("Add to stickers"), [=, this](QDialog *over, const QString &shown) {
			const auto item = of(shown);
			if (const auto own = ownSticker(item); !own.isEmpty()) removeSticker(own, over);
			else if (const auto known = str(item, "sticker_id"); !known.isEmpty()) addSticker(known, over);
			else makeStickers({ shown }, over);
		}, [=, this](const QString &shown) {
			const auto item = of(shown);
			if (!ownSticker(item).isEmpty()) return tr("Remove from stickers");
			return stickers.makes || !str(item, "sticker_id").isEmpty() ? tr("Add to stickers") : QString();
		} });
	}
	return result;
}

void ChatWindow::State::openFile(const QString &path) {
	if (path.isEmpty()) return notify(tr("This file is no longer on this Mac."));
	const auto photos = photosHere();
	const auto choices = photos.items->contains(path) ? photos.choices : QList<ChatPreview::Choice>();
	if (ChatPreview::show(w, path, {}, photos.paths, choices) || ChatPreview::open(path)) return;
	notify(QFileInfo::exists(path) ? tr("SZ Chat can’t open this kind of file. Use Save as… to keep a copy.")
		: tr("This file is no longer on this Mac."));
}

// Whoever clicks a picture wants to see it: its small copy at once, and the picture itself there as soon as it is here.
void ChatWindow::State::openComing(const QJsonObject &item) {
	const auto little = str(obj(item, "thumbnail"), "path");
	if (little.isEmpty() || !filePath(item).isEmpty() || flag(item, "sticker") || !isPicture(item)) return;
	const auto key = itemKey(item);
	const auto name = str(obj(item, "file"), "name");
	const auto photos = photosHere(key, little);
	auto window = ChatPreview::coming(w, little, name.isEmpty() ? tr("Picture") : name, tr("Loading the full picture…"), photos.paths, photos.choices);
	if (window.arrived) comingPhotos.insert(key, { std::move(window), photos.items });
}

void ChatWindow::State::bringPhoto(const QString &key, const QJsonObject &item) {
	const auto photo = comingPhotos.constFind(key);
	if (photo == comingPhotos.cend()) return;
	const auto path = filePath(item);
	if (!path.isEmpty()) {
		photo->items->insert(path, item);
		const auto arrived = photo->window.arrived;
		comingPhotos.erase(photo);
		return arrived(path);
	}
	// Failed, or offered again: it isn’t on its way any more. A second click in the chat opens it anew.
	auto ended = str(item, "state") == u"failed" && !getting.contains(key);
	for (const auto value : item[u"actions"].toArray()) {
		const auto command = value[u"action"].toString();
		ended |= command == u"accept_offer" || command == u"fetch_from_device" || command == u"fetch_from_friend";
	}
	if (!ended) return;
	const auto note = photo->window.note;
	comingPhotos.erase(photo);
	note(tr("Couldn’t load the full picture."));
}

void ChatWindow::State::saveFile(const QJsonObject &item, QWidget *over) {
	const auto path = filePath(item);
	auto name = str(obj(item, "file"), "name");
#ifdef Q_OS_WIN
	// Names from other systems may have characters that Windows takes in no name, and its dialog then saves nothing.
	static const auto refused = QRegularExpression(uR"([<>:"/\\|?*\x00-\x1f])"_q);
	name.replace(refused, u"-"_q);
#endif
	const auto folder = QStandardPaths::writableLocation(QStandardPaths::DownloadLocation);
	const auto target = QFileDialog::getSaveFileName(over ? over : w, tr("Save as"),
		folder + u"/"_q + QFileInfo(name.isEmpty() ? path : name).fileName());
	if (target.isEmpty()) return;
	notify(ChatPreview::save(path, target) ? tr("Saved") : tr("Couldn’t save this file."));
}

void ChatWindow::State::removeItems(const QStringList &keys) {
	const auto count = int(keys.size());
	// What is still waiting, or wasn’t sent, the others don’t have.
	auto waiting = 0, failed = 0;
	for (const auto value : shownItems()) {
		const auto item = value.toObject();
		if (!keys.contains(itemKey(item))) continue;
		const auto sign = signOf(item);
		waiting += sign == u"waiting" ? 1 : 0;
		failed += sign == u"failed" ? 1 : 0;
	}
	const auto others = failed == count ? QString()
		: waiting + failed == count ? (count == 1 ? tr("If it’s already on its way, the others in this chat still get it.")
			: tr("What is already on its way still reaches the others in this chat."))
		: waiting + failed ? tr("Only from SZ Chat. The others in this chat still have what was sent.")
		: tr("Only from SZ Chat. The others in this chat still have it.");
	if (!linkedChat() || !count || !confirm(count == 1 ? tr("Delete this message?") : tr("Delete %1 messages?").arg(count),
		channelChat() ? tr("Only on this Mac. The others in the channel still have it.")
			: others, tr("Delete"))) return;
	for (const auto &key : keys) {
		send(u"delete_message_here"_q, { { u"conversation_id"_q, id }, { u"item_id"_q, key } });
	}
	if (!picked.keys.isEmpty()) stopPicking();
}

void ChatWindow::State::recall(const QJsonObject &item, const QJsonObject &offer) {
	const auto handle = itemKey(item);
	const auto late = [&] {
		if (!tooLate(handle, u"recall_message"_q)) return false;
		notify(tr("It’s too late to delete this message for everyone."));
		return true;
	};
	if (late()) return;
	const auto active = chatToken;
	const auto ask = obj(offer, "confirm");
	if (ask.isEmpty()
		? !confirm(tr("Delete for everyone?"), tr("It disappears from the chat for everyone."), tr("Delete"))
		: !confirm(str(ask, "title"), str(ask, "body"), str(ask, "confirm_label"))) return;
	// The question may have stood there for a while.
	if (active != chatToken || late()) return;
	send(u"recall_message"_q, { { u"conversation_id"_q, id }, { u"item_id"_q, handle } }, [=, this](bool ok, QJsonObject error) {
		if (!ok && linkedChat() && str(error, "code") == u"stale") notify(tr("It’s too late to delete this message for everyone."));
	});
}

void ChatWindow::State::react(const QJsonObject &item, const QString &emoji, bool local) {
	const auto chat = grouped ? u"group:"_q + id : id;
	auto fields = QJsonObject{{ u"conversation_id"_q, chat }, { u"item_id"_q, itemKey(item) }, { u"emoji"_q, emoji }};
	if (local) fields.insert(u"local"_q, true);
	send(u"react"_q, fields);
}

namespace {

struct Parcel {
	QString text;
	QStringList paths, names;
	QString album;
};

}

// To any chat one can write in, from any chat.
void ChatWindow::State::forward(const QStringList &keys) {
	if (!online || dialog) return;
	auto parcels = QList<Parcel>();
	auto files = false;
	auto pictures = true;
	auto all = 0;
	auto missing = 0;
	for (const auto value : shownItems()) {
		const auto key = itemKey(value.toObject());
		if (!keys.contains(key)) continue;
		const auto item = itemWith(key);
		if (str(item, "kind") == u"message") {
			parcels.append({ plainText(item), {}, {}, {} });
			continue;
		}
		++all;
		if (const auto path = filePath(item); !path.isEmpty()) {
			const auto words = quoted(item).body;
			const auto album = str(obj(item, "album"), "id");
			const auto name = str(obj(item, "file"), "name");
			// Photos of one album stay together.
			if (!album.isEmpty() && words.isEmpty() && !parcels.isEmpty() && parcels.back().album == album) {
				parcels.back().paths.append(path);
				parcels.back().names.append(name);
			} else {
				parcels.append({ words, { path }, { name }, album });
			}
			files = true;
			pictures = pictures && pictureFile(path);
		} else {
			++missing;
			// The words go along with the photos that are here.
			const auto album = str(obj(item, "album"), "id");
			if (const auto words = quoted(item).body; !words.isEmpty() && !album.isEmpty()) parcels.append({ words, {}, {}, album });
		}
	}
	if (parcels.isEmpty()) {
		if (missing) notify(missing == 1 ? tr("This file isn’t on this Mac yet.") : tr("These files aren’t on this Mac yet."));
		return;
	}
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"forwardDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Forward to"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto chats = new QListWidget();
	chats->setObjectName(u"forwardChats"_q);
	chats->setIconSize({ st::inset, st::inset });
	struct Target {
		QJsonObject row;
		QString ref;
		qint64 moment = 0;
	};
	auto targets = QList<Target>();
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		if (str(row, "drop_label").isEmpty() || !settled(row) || flag(row, "blocked") || carrier(key)) continue;
		targets.append({ row, key, row[u"timestamp_ms"].toInteger() });
	}
	for (const auto value : plugin.rows) {
		const auto row = value.toObject();
		const auto key = str(row, "conversation_id");
		if (!flag(row, "can_send") || (files && (key.startsWith(u"channel:"_q) ? !pictures : str(row, "drop_label").isEmpty()))) continue;
		targets.append({ row, key, row[u"timestamp_ms"].toInteger() });
	}
	for (const auto value : groupList[u"groups"].toArray()) {
		const auto row = value.toObject();
		const auto takes = row[u"features"].toArray();
		if (!flag(row, "can_send") || str(row, "state") != u"active"
			|| (files && !takes.contains(u"file"_q) && !(pictures && takes.contains(u"photo"_q)))) continue;
		targets.append({ row, u"group:"_q + str(row, "group_id"), qint64(row[u"updated_at"].toDouble() * 1000) });
	}
	std::stable_sort(targets.begin(), targets.end(), [](const Target &a, const Target &b) { return a.moment > b.moment; });
	for (const auto &target : targets) {
		const auto app = obj(target.row, "app");
		const auto name = str(target.row, "title");
		const auto item = target.ref.startsWith(u"channel:"_q) ? new QListWidgetItem(appIcon(u"!channel"_q, {}), name, chats)
			: app.isEmpty() ? new QListWidgetItem(name, chats)
			: new QListWidgetItem(appIcon(str(app, "source"), str(app, "name")), name, chats);
		item->setData(Qt::UserRole, target.ref);
		item->setToolTip(str(app, "name").toHtmlEscaped());
	}
	if (missing) {
		const auto left = label(all == 1 ? tr("The file isn’t on this Mac yet and won’t be forwarded.")
			: (missing == 1 ? tr("%1 of %2 files isn’t on this Mac yet and won’t be forwarded.")
				: tr("%1 of %2 files aren’t on this Mac yet and won’t be forwarded.")).arg(missing).arg(all), u"meta"_q, true);
		left->setObjectName(u"forwardMissing"_q);
		box->addWidget(left);
	}
	box->addWidget(chats, 1);
	const auto filter = ListSearch::above(chats, box, tr("Find chats"));
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelForward"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	foot->addWidget(cancel);
	const auto go = button(tr("Forward"), u"sendForward"_q, u"primary"_q);
	go->setEnabled(false);
	foot->addWidget(go);
	box->addLayout(foot);
	connect(chats, &QListWidget::itemSelectionChanged, popup, [=] { go->setEnabled(!chats->selectedItems().isEmpty()); });
	// One token per message and chat, so that trying again can’t send anything twice.
	const auto tokens = std::make_shared<QHash<QString, QString>>();
	const auto pass = [=, this] {
		if (!online || dialog != popup || chats->selectedItems().isEmpty()) return;
		const auto ref = chats->selectedItems().first()->data(Qt::UserRole).toString();
		const auto name = chats->selectedItems().first()->text();
		const auto room = ref.startsWith(u"group:"_q);
		const auto left = std::make_shared<int>(int(parcels.size()));
		const auto failed = std::make_shared<bool>(false);
		popup->setEnabled(false);
		for (auto i = 0; i < parcels.size(); ++i) {
			const auto &parcel = parcels[i];
			auto &nonce = (*tokens)[ref + u'/' + QString::number(i)];
			if (nonce.isEmpty()) nonce = token();
			const auto words = room && parcel.paths.isEmpty();
			auto fields = QJsonObject{ { words ? u"group_id"_q : u"conversation_id"_q, words ? ref.mid(6) : ref },
				{ u"client_token"_q, nonce } };
			auto command = words ? u"send_group_message"_q : u"send_message"_q;
			if (!parcel.paths.isEmpty() && parcel.text.isEmpty()) command = u"send_files"_q;
			if (!parcel.text.isEmpty()) fields.insert(u"text"_q, parcel.text);
			const auto slot = parcel.text.isEmpty() ? u"files"_q : u"attachments"_q;
			const auto done = [=, this, guard = QPointer<QDialog>(popup)](bool ok) {
				if (!ok) *failed = true;
				if (--*left) return;
				if (guard) guard->setEnabled(true);
				if (*failed) return;
				if (guard) guard->accept();
				if (!picked.keys.isEmpty()) stopPicking();
				notify(tr("Forwarded to %1").arg(name));
			};
			auto all = QJsonArray();
			for (auto j = 0; j < parcel.paths.size(); ++j) {
				all.append(QJsonObject{ { u"path"_q, parcel.paths[j] }, { u"display_name"_q, parcel.names[j] } });
			}
			if (files && linkedRef(ref) && !ref.startsWith(u"channel:"_q)) {
				if (!all.isEmpty()) fields.insert(slot, all);
				sendLinked(command, fields, slot, false, done);
			} else if (parcel.paths.isEmpty()) {
				send(command, fields, [=](bool ok, QJsonObject) { done(ok); });
			} else if (ref.startsWith(u"channel:"_q)) {
				channelPictures(parcel.paths, [=, this](QJsonArray ready, PictureFolder folder) {
					if (ready.isEmpty()) return done(false);
					auto args = fields;
					args.insert(slot, ready);
					send(command, args, [=](bool ok, QJsonObject) {
						(void)folder;
						done(ok);
					});
				});
			} else {
				fields.insert(slot, all);
				send(command, fields, [=](bool ok, QJsonObject) { done(ok); });
			}
		}
	};
	connect(go, &QPushButton::clicked, popup, pass);
	connect(chats, &QListWidget::itemDoubleClicked, popup, pass);
	popup->show();
	if (filter->isVisible()) filter->setFocus();
	else chats->setFocus();
}

void ChatWindow::State::loadMembers(const QString &chat, int offset, QJsonArray before,
		std::function<void(QJsonArray, bool)> done) {
	const auto own = chat.startsWith(u"group:"_q);
	const auto request = own ? host->send(u"group_members"_q, { { u"group_id"_q, chat.mid(6) }, { u"offset"_q, offset } })
		: host->send(u"conversation_members"_q, { { u"conversation_id"_q, chat }, { u"offset"_q, offset } });
	callbacks.insert(request, [=, this](bool ok, QJsonObject page) {
		auto list = before;
		const auto next = page[u"members"].toArray();
		for (const auto value : next) list.append(value);
		if (ok && flag(page, own ? "has_more_members" : "more") && !next.isEmpty() && list.size() < 2000) {
			loadMembers(chat, int(list.size()), list, done);
		} else {
			done(list, ok);
		}
	});
}

void ChatWindow::State::chatMembers(QVBoxLayout *box, const QString &chat, QLabel *count) {
	auto inside = static_cast<QVBoxLayout*>(nullptr);
	const auto list = scroll(u"memberList"_q, &inside);
	box->addWidget(list, 1);
	inside->addWidget(label(tr("Loading…"), u"meta"_q));
	inside->addStretch();
	const auto filter = new ListSearch(list, [=](const QString &query) {
		auto count = ListSearch::Count();
		for (auto i = 0; i < inside->count(); ++i) {
			const auto view = inside->itemAt(i)->widget();
			if (!view || !view->property("name").isValid()) continue;
			const auto shown = ListSearch::matches(view->property("name").toString(), query);
			view->setVisible(shown);
			++count.all;
			count.shown += shown ? 1 : 0;
		}
		return count;
	});
	filter->setPlaceholderText(tr("Find members"));
	filter->setAccessibleName(tr("Find members"));
	box->insertWidget(box->indexOf(list), filter);
	loadMembers(chat, 0, {}, [=, this, guard = QPointer<QWidget>(list)](QJsonArray people, bool ok) {
		if (!guard) return;
		clear(inside);
		if (!ok && people.isEmpty()) {
			inside->addWidget(label(tr("Couldn’t load the members. Go back and try again."), u"meta"_q, true));
		}
		list->setVisible(!ok || !people.isEmpty());
		// Without a list nothing else takes the room below.
		if (!list->isVisibleTo(list->parentWidget())) box->addStretch(1);
		// In a large group the two numbers may never quite meet. Then a few that are missing are no news.
		const auto known = int(people.size());
		const auto listed = std::ranges::any_of(people, [](const QJsonValue &one) { return flag(one.toObject(), "self"); }) ? known : known + 1;
		const auto here = str(conversation, "conversation_id") == chat ? conversation[u"member_count"].toInt() : 0;
		const auto all = here ? here : row(chat)[u"member_count"].toInt();
		const auto partly = ok && all > listed && (all - listed) * 20 > all;
		if (partly) count->setText(known ? tr("%1 of %2 members so far").arg(known).arg(all) : tr("The %1 members aren’t listed yet").arg(all));
		else if (known) count->setText(tr("%1 members").arg(std::max(known, all)));
		for (const auto value : people) {
			const auto person = value.toObject();
			const auto name = str(person, "name");
			const auto tile = new QWidget();
			tile->setProperty("name", name);
			const auto line = new QHBoxLayout(tile);
			line->setContentsMargins(0, st::unit, 0, st::unit);
			line->addWidget(new Avatar(obj(person, "avatar"), name, st::smallAvatar));
			line->addWidget(new Elided(flag(person, "self") ? tr("%1 (you)").arg(name) : name, u"name"_q), 1);
			const auto member = str(person, "id");
			if (!flag(person, "self") && !member.isEmpty()) {
				tile->setFocusPolicy(Qt::TabFocus);
				tile->setAccessibleName(name);
				tappable(tile, [] { return true; }, [=, this] { showPerson(member, chat); });
			}
			inside->addWidget(tile);
		}
		inside->addStretch();
		showAll(inside);
		filter->expect(0);
	});
}
