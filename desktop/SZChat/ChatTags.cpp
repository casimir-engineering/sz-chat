#include "ChatWindowState.h"

#include <QtWidgets/QApplication>
#include <QtWidgets/QHBoxLayout>

#include <algorithm>
#include <utility>

using namespace ChatUi;

bool ChatWindow::State::canTag(const QString &ref, bool linkedContact) const {
	if (!online || !supportsChatTags || !obj(inbox, "removed").isEmpty() || ref.isEmpty()) return false;
	if (linkedContact) return true; // The helper validates the opaque tag_ref it provided.
	return !ref.startsWith(u"request:"_q) && !ref.startsWith(u"folder:"_q)
		&& !ref.startsWith(u"channel:"_q) && !ref.contains(u":contacts/"_q)
		&& (ref == openRef() || !row(ref).isEmpty() || linkedRef(ref));
}

bool ChatWindow::State::tagMatches(const QString &ref, const QString &query) const {
	if (!supportsChatTags || !obj(inbox, "removed").isEmpty()) return false;
	const auto found = tagsByChat.constFind(ref);
	return found != tagsByChat.cend() && std::any_of(found->cbegin(), found->cend(), [&](const QString &name) {
		return ListSearch::matches(name, query);
	});
}

void ChatWindow::State::queueChatTags(const QString &query) {
	if (supportsChatTags && !query.trimmed().isEmpty()) tagsRefresh.start(180);
}

void ChatWindow::State::acceptChatTags(const QJsonObject &data) {
	const auto next = data[u"revision"].toInteger(-1);
	if (next < 0 || next < tagsRevision || !data[u"tags"].isArray()) return;
	tagsRevision = next;
	auto byChat = QHash<QString, QStringList>();
	const auto aliases = obj(data, "contact_aliases");
	for (const auto value : data[u"tags"].toArray()) {
		const auto tag = value.toObject();
		const auto name = str(tag, "name");
		for (const auto chat : tag[u"chat_ids"].toArray()) {
			const auto ref = chat.toString();
			byChat[ref].append(name);
			if (const auto alias = aliases[ref].toString(); !alias.isEmpty()) byChat[alias].append(name);
		}
	}
	// Linking or hiding a chat can change projected membership at the same revision.
	if (byChat == tagsByChat) return;
	tagsByChat = std::move(byChat);
	if (search && !search->text().trimmed().isEmpty()) refreshList();
	if (book.search && !book.search->text().trimmed().isEmpty()) renderContacts();
}

QPushButton *ChatWindow::State::chatTagsButton(const QString &ref, QDialog *parent, bool linkedContact) {
	if (!canTag(ref, linkedContact)) return nullptr;
	const auto guard = QPointer<QDialog>(parent);
	const auto nested = parent != nullptr;
	return control(u"chatTags"_q, tr("Tags…"), [=, this] {
		if (!nested || guard) editChatTags(ref, guard, linkedContact);
	});
}

void ChatWindow::State::editChatTags(const QString &ref, QDialog *parent, bool linkedContact) {
	const auto modal = QApplication::activeModalWidget();
	if (!canTag(ref, linkedContact) || (modal && modal != parent) || (!parent && dialog)) return;
	const auto popup = new QDialog(parent ? static_cast<QWidget*>(parent) : w);
	popup->setObjectName(u"chatTagsDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setWindowTitle(tr("Tags"));
	popup->setFixedWidth(st::columnWidth);
	if (!parent) dialog = popup;
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	box->addWidget(label(tr("Tags"), u"title"_q));
	box->addWidget(label(tr("Choose tags for this chat. Tags stay on this device and appear in search."), u"meta"_q, true));
	const auto list = ChatHide::personal(new QListWidget());
	list->setObjectName(u"chatTagsList"_q);
	list->setAccessibleName(tr("Tags on this device"));
	list->setMaximumHeight(st::dialogHeight / 2);
	list->hide();
	box->addWidget(list);
	const auto name = ChatHide::personal(new QLineEdit());
	name->setObjectName(u"newChatTag"_q);
	name->setAccessibleName(tr("New tag"));
	name->setPlaceholderText(tr("New tag"));
	name->setMaxLength(160); // The helper counts up to 80 Unicode scalars.
	name->setEnabled(false);
	box->addWidget(name);
	const auto note = label(tr("Loading…"), u"meta"_q, true);
	box->addWidget(note);
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelChatTags"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	actions->addWidget(cancel);
	const auto save = button(tr("Save"), u"saveChatTags"_q, u"primary"_q);
	save->setEnabled(false);
	actions->addWidget(save);
	box->addLayout(actions);

	const auto guard = QPointer<QDialog>(popup);
	const auto load = [=, this](const QString &message, const QHash<QString, bool> &edits) {
		list->setEnabled(false);
		name->setEnabled(false);
		save->setEnabled(false);
		send(u"chat_tags"_q, {}, [=, this](bool ok, QJsonObject data) {
			if (!guard) return;
			if (!ok || data[u"revision"].toInteger(-1) < 0 || !canTag(ref, linkedContact)) return guard->reject();
			acceptChatTags(data);
			guard->setProperty("tagsRevision", data[u"revision"].toVariant());
			list->clear();
			for (const auto value : data[u"tags"].toArray()) {
				const auto tag = value.toObject();
				const auto id = str(tag, "id");
				const auto item = new QListWidgetItem(legible(str(tag, "name")), list);
				const auto applies = tag[u"chat_ids"].toArray().contains(ref);
				item->setData(Qt::UserRole, id);
				item->setData(Qt::UserRole + 1, applies);
				item->setCheckState(edits.value(id, applies) ? Qt::Checked : Qt::Unchecked);
			}
			list->setVisible(list->count() > 0);
			list->setEnabled(true);
			name->setEnabled(true);
			save->setEnabled(true);
			note->setText(message);
			note->setVisible(!message.isEmpty());
			if (!list->count()) name->setFocus();
		});
	};
	connect(save, &QPushButton::clicked, popup, [=, this] {
		if (!canTag(ref, linkedContact)) return popup->reject();
		const auto ids = QJsonArray{ ref };
		auto changes = QJsonArray();
		auto edits = QHash<QString, bool>();
		for (int i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			const auto applies = item->checkState() == Qt::Checked;
			if (applies == item->data(Qt::UserRole + 1).toBool()) continue;
			const auto id = item->data(Qt::UserRole).toString();
			edits.insert(id, applies);
			changes.append(QJsonObject{{ u"op"_q, applies ? u"add"_q : u"remove"_q },
				{ u"tag_id"_q, id }, { u"chat_ids"_q, ids }});
		}
		const auto added = name->text().trimmed();
		if (!added.isEmpty()) changes.append(QJsonObject{{ u"op"_q, u"create"_q }, { u"name"_q, added }, { u"chat_ids"_q, ids }});
		if (changes.isEmpty()) return popup->accept();
		if (changes.size() > 64) {
			note->setText(tr("Change up to 64 tags at a time."));
			note->show();
			return;
		}
		const auto revision = QJsonValue::fromVariant(popup->property("tagsRevision"));
		list->setEnabled(false);
		name->setEnabled(false);
		save->setEnabled(false);
		askQuietly(u"chat_tags_apply"_q, {{ u"revision"_q, revision }, { u"actions"_q, changes }},
			[=, this](bool ok, QJsonObject data) {
				if (ok) acceptChatTags(data);
				if (!guard) return;
				if (ok) return guard->accept();
				const auto code = str(data, "code");
				if (code == u"stale") return load(tr("Tags changed. Review them and try again."), edits);
				note->setText(code == u"name_taken" ? tr("Choose the existing tag with that name.")
					: tr("Couldn’t save tags. Try again."));
				note->show();
				list->setEnabled(true);
				name->setEnabled(true);
				save->setEnabled(true);
			});
	});
	connect(name, &QLineEdit::returnPressed, save, &QPushButton::click);
	popup->show();
	load({}, {});
}
