#include "ChatFind.h"
#include "ChatItems.h"
#include "ChatWindowState.h"

#include <QtCore/QLocale>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QScrollArea>

#include <algorithm>

// Photos and files: up to which size they come by themselves, what each chat's take on this computer, and deleting them.

using namespace ChatUi;

namespace {

struct Kind {
	QString key;
	QString name;
};

QList<Kind> kinds() {
	return { { u"media"_q, QObject::tr("Photos and videos") }, { u"voice"_q, QObject::tr("Voice messages") }, { u"files"_q, QObject::tr("Files") } };
}

qint64 bytesOf(const QJsonObject &chat, const QString &kind) {
	return chat[QString(kind + u"_bytes"_q)].toInteger();
}

qint64 bytesOf(const QJsonObject &chat) {
	auto result = qint64();
	for (const auto &kind : kinds()) result += bytesOf(chat, kind.key);
	return result;
}

QString sized(qint64 bytes) {
	return QLocale().formattedDataSize(bytes, bytes < 1'000'000 ? 0 : 1, QLocale::DataSizeSIFormat);
}

QString stays(int kept) {
	if (!kept) return {};
	return u" "_q + (kept == 1 ? QObject::tr("One file stayed, because it is still being sent or is nowhere else.")
		: QObject::tr("%1 files stayed, because they are still being sent or are nowhere else.").arg(kept));
}

}

void ChatWindow::State::applyFiles(const QJsonObject &settings) {
	autoFiles = settings;
	filesButton->setVisible(storage || !autoFiles.isEmpty());
}

// How many chats have photos or files that can be deleted.
void ChatWindow::State::countStoredChats(std::function<void(int)> done) {
	askQuietly(u"storage"_q, {}, [=](bool ok, QJsonObject data) {
		const auto chats = data[u"chats"].toArray();
		done(!ok ? 0 : int(std::count_if(chats.begin(), chats.end(), [](const QJsonValue &chat) { return bytesOf(chat.toObject()) > 0; })));
	});
}

void ChatWindow::State::filesPage() {
	if (!online || dialog || (!currentCall.isEmpty() && !compact)) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"filesDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Photos and files"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setMinimumWidth(st::sideWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);

	// A computer has no mobile data, so there is one size for it.
	const auto sizes = obj(autoFiles, "wifi");
	if (!sizes.isEmpty()) {
		box->addWidget(label(tr("Download automatically"), u"section"_q));
		const auto up = new QComboBox();
		up->setObjectName(u"autoFiles"_q);
		up->setAccessibleName(tr("Download automatically"));
		for (const auto value : sizes[u"choices"].toArray()) up->addItem(str(value.toObject(), "label"), value[u"mb"].toInt());
		up->setCurrentIndex(up->findData(sizes[u"mb"].toInt()));
		box->addWidget(up);
		box->addWidget(label(tr("For photos, voice messages and videos in chats with one friend, and for photos up to 10 MB in linked apps. In groups, photos up to 10 MB always download."), u"meta"_q, true));
		connect(up, &QComboBox::activated, popup, [=, this, before = std::make_shared<int>(up->currentIndex())](int index) {
			if (index == *before) return;
			const auto guard = QPointer<QComboBox>(up);
			send(u"set_auto_files"_q, {{ u"wifi_mb"_q, up->itemData(index).toInt() }}, [=](bool ok, QJsonObject) {
				if (!guard) return;
				if (ok) *before = index;
				else guard->setCurrentIndex(*before);
			});
		});
	}

	if (storage) {
		popup->resize(st::columnWidth, st::dialogHeight);
		if (!sizes.isEmpty()) box->addSpacing(st::gap);
		box->addWidget(label(tr("Space used on this computer"), u"section"_q));
		const auto totals = new QVBoxLayout();
		totals->setSpacing(st::unit);
		box->addLayout(totals);
		totals->addWidget(label(tr("Adding up…"), u"meta"_q));
		const auto result = label({}, u"meta"_q, true);
		result->setObjectName(u"storageResult"_q);
		result->hide();
		box->addWidget(result);
		const auto heading = label(tr("By chat"), u"section"_q);
		heading->hide();
		const auto list = new QWidget();
		const auto lines = new QVBoxLayout(list);
		lines->setContentsMargins(0, 0, 0, 0);
		lines->setSpacing(0);
		const auto area = new QScrollArea();
		area->setObjectName(u"storageChats"_q);
		area->setFrameShape(QFrame::NoFrame);
		area->setWidgetResizable(true);
		area->setWidget(list);
		const auto search = new ListSearch(area, [=](const QString &query) {
			auto count = ListSearch::Count();
			for (auto i = 0; i < lines->count(); ++i) {
				const auto one = lines->itemAt(i)->widget();
				if (!one) continue;
				const auto shown = ListSearch::matches(one->property("title").toString(), query);
				one->setVisible(shown);
				++count.all;
				count.shown += shown ? 1 : 0;
			}
			return count;
		});
		search->setPlaceholderText(tr("Find chats"));
		search->setAccessibleName(search->placeholderText());
		box->addSpacing(st::gap);
		box->addWidget(heading);
		box->addWidget(search);
		box->addWidget(area, 1);
		// Takes the room of the list while there is none.
		const auto rest = new QWidget();
		box->addWidget(rest, 1);

		const auto all = control(u"clearAll"_q, tr("Delete photos and files…"), [] {});
		all->hide();
		const auto foot = new QHBoxLayout();
		foot->addWidget(all);
		foot->addStretch();
		const auto done = button(tr("Done"), u"closeFiles"_q, u"primary"_q);
		connect(done, &QPushButton::clicked, popup, &QDialog::accept);
		foot->addWidget(done);
		box->addLayout(foot);

		const auto guard = QPointer<QDialog>(popup);
		const auto chats = std::make_shared<QList<QJsonObject>>();
		const auto load = std::make_shared<std::function<void()>>();
		const auto remove = [=, this, again = std::weak_ptr(load)](const QJsonObject &chat, const QStringList &chosen) {
			area->setEnabled(false);
			all->setEnabled(false);
			result->setText(tr("Deleting…"));
			result->show();
			auto fields = QJsonObject{{ u"kinds"_q, QJsonArray::fromStringList(chosen) }};
			if (!chat.isEmpty()) fields.insert(u"conversation_id"_q, str(chat, "conversation_id"));
			askQuietly(u"clear_storage"_q, fields, [=](bool ok, QJsonObject data) {
				if (!guard) return;
				area->setEnabled(true);
				all->setEnabled(true);
				result->setText(ok ? tr("%1 deleted.").arg(sized(data[u"freed_bytes"].toInteger())) + stays(data[u"kept"].toInt())
					: tr("The files couldn’t be deleted. Try again."));
				if (const auto call = again.lock()) (*call)();
			});
		};
		const auto ask = [=, this](const QJsonObject &chat) {
			const auto key = str(chat, "conversation_id");
			const auto title = str(chat, "title");
			const auto question = new QDialog(popup);
			question->setObjectName(u"clearDialog"_q);
			question->setAttribute(Qt::WA_DeleteOnClose);
			question->setWindowModality(Qt::WindowModal);
			question->setMinimumWidth(st::sideWidth);
			question->setMaximumWidth(st::columnWidth);
			const auto parts = new QVBoxLayout(question);
			parts->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
			parts->setSpacing(st::inset);
			parts->addWidget(label(chat.isEmpty() ? tr("Delete the photos and files of all chats?")
				: tr("Delete the photos and files of %1?").arg(title), u"section"_q, true));
			auto checks = QList<QCheckBox*>();
			auto taken = QHash<QString, qint64>();
			const auto from = chat.isEmpty() ? *chats : QList<QJsonObject>{ chat };
			for (const auto &kind : kinds()) {
				auto bytes = qint64();
				for (const auto &one : from) bytes += bytesOf(one, kind.key);
				if (!bytes) continue;
				taken.insert(kind.key, bytes);
				checks.append(settingCheck(parts, kind.key, tr("%1 · %2").arg(kind.name, sized(bytes)), true));
			}
			parts->addWidget(label(tr("They are deleted from this computer. Messages stay.") + u" "_q
				+ (chat.isEmpty() ? tr("Some may be gone for good: you can only get one again while the person who sent it still has it.")
				: key.startsWith(u"group:"_q) ? tr("Some may be gone for good: you can only get one again while the person who sent it, or the one who created the group, still has it.")
				: linkedRef(key) ? tr("You can download them again as long as the other app still has them.")
				: tr("Some may be gone for good: you can only get one again while %1 still has it.").arg(title)), u"meta"_q, true));
			const auto actions = new QHBoxLayout();
			actions->addStretch();
			const auto no = button(tr("Cancel"), u"cancelClear"_q);
			no->setDefault(true);
			connect(no, &QPushButton::clicked, question, &QDialog::reject);
			actions->addWidget(no);
			const auto yes = button({}, u"clearFiles"_q, u"danger"_q);
			yes->setAutoDefault(false);
			actions->addWidget(yes);
			parts->addLayout(actions);
			const auto update = [=] {
				auto bytes = qint64();
				for (const auto check : checks) if (check->isChecked()) bytes += taken.value(check->objectName());
				yes->setEnabled(bytes > 0);
				yes->setText(bytes > 0 ? tr("Delete %1").arg(sized(bytes)) : tr("Delete"));
			};
			for (const auto check : checks) connect(check, &QCheckBox::toggled, question, update);
			update();
			connect(yes, &QPushButton::clicked, question, [=] {
				auto chosen = QStringList();
				for (const auto check : checks) if (check->isChecked()) chosen.append(check->objectName());
				question->accept();
				remove(chat, chosen);
			});
			question->show();
		};
		connect(all, &QPushButton::clicked, popup, [=] { ask({}); });
		*load = [=, this] {
			askQuietly(u"storage"_q, {}, [=, this](bool ok, QJsonObject data) {
				if (!guard) return;
				clear(totals);
				if (!ok) {
					totals->addWidget(label(tr("Couldn’t look this up. Close this and try again."), u"meta"_q, true));
					return;
				}
				chats->clear();
				auto files = qint64();
				for (const auto value : data[u"chats"].toArray()) {
					const auto chat = value.toObject();
					files += bytesOf(chat) + chat[u"kept_bytes"].toInteger();
					if (bytesOf(chat) > 0) chats->append(chat);
				}
				const auto total = [&](const QString &name, qint64 bytes) {
					const auto row = new QWidget();
					const auto across = new QHBoxLayout(row);
					across->setContentsMargins(0, 0, 0, 0);
					across->addWidget(label(name), 1);
					across->addWidget(label(sized(bytes), u"meta"_q));
					totals->addWidget(row);
				};
				total(tr("Photos and files"), files);
				total(tr("Messages"), data[u"messages_bytes"].toInteger());
				total(tr("Other"), data[u"other_bytes"].toInteger());
				clear(lines);
				for (const auto &chat : std::as_const(*chats)) {
					const auto key = str(chat, "conversation_id");
					const auto title = str(chat, "title");
					auto has = QStringList();
					for (const auto &kind : kinds()) if (bytesOf(chat, kind.key) > 0) has.append(kind.name);
					auto row = ChatRow{ u"storage-"_q + key, title, has.join(u" · "_q), sized(bytesOf(chat)), obj(chat, "avatar") };
					row.group = key.startsWith(u"group:"_q);
					const auto tile = rowButton(row, palette);
					tile->setProperty("title", title);
					connect(tile, &QAbstractButton::clicked, popup, [=] { ask(chat); });
					lines->addWidget(tile);
				}
				lines->addStretch();
				heading->setVisible(!chats->isEmpty());
				area->setVisible(!chats->isEmpty());
				rest->setVisible(chats->isEmpty());
				all->setVisible(chats->size() > 1);
				search->refresh();
			});
		};
		// It lives as long as the window does.
		connect(popup, &QObject::destroyed, this, [load] { *load = {}; });
		area->hide();
		(*load)();
	} else {
		const auto foot = new QHBoxLayout();
		foot->addStretch();
		const auto done = button(tr("Done"), u"closeFiles"_q, u"primary"_q);
		connect(done, &QPushButton::clicked, popup, &QDialog::accept);
		foot->addWidget(done);
		box->addLayout(foot);
	}
	popup->show();
}
