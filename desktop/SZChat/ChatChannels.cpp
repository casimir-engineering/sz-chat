#include "ChatWindowState.h"
#include "ChatPreview.h"
#include "ChatWords.h"

#include <QtCore/QDateTime>
#include <QtCore/QFileInfo>
#include <QtGui/QPainter>
#include <QtWidgets/QHBoxLayout>

using namespace ChatUi;

// To the library a channel is a chat like any other. Here is what only channels have: joining and leaving, where
// feedback came from, and what is done.

namespace {

constexpr auto kPictureSide = 4096;
constexpr auto kMarkText = 200;

QString moment(qint64 ms) {
	if (ms <= 0) return {};
	const auto when = QDateTime::fromMSecsSinceEpoch(ms);
	return when.toString(when.date() == QDate::currentDate() ? u"HH:mm"_q : u"MMM d HH:mm"_q);
}

QString joined(QStringList parts) {
	parts.removeAll(QString());
	return parts.join(u" · "_q);
}

QString writerName(const QJsonObject &author) {
	if (flag(author, "mine")) return QObject::tr("You");
	const auto name = str(author, "name").simplified();
	if (!name.isEmpty()) return name;
	const auto id = str(author, "friends_id");
	return id.isEmpty() ? QObject::tr("No name") : id;
}

// Says that an item is done. Pressing it says who marked it, and when.
QWidget *doneNote(const QJsonObject &done) {
	const auto root = new QWidget();
	root->setObjectName(u"doneNote"_q);
	const auto box = new QVBoxLayout(root);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::line);
	const auto words = ChatWords::dotted(str(done, "text")).simplified();
	const auto line = label(u"✅ "_q + (words.isEmpty() ? QObject::tr("Done") : words), u"name"_q, true);
	if (!words.isEmpty()) ChatHide::personal(line);
	box->addWidget(line);
	const auto who = ChatHide::personal(label(joined({ writerName(obj(done, "author")),
		flag(done, "sending") ? QObject::tr("Sending") : moment(done[u"timestamp_ms"].toInteger()) }), u"meta"_q, true));
	who->setObjectName(u"doneBy"_q);
	who->hide();
	box->addWidget(who);
	line->setFocusPolicy(Qt::TabFocus);
	tappable(line, [] { return true; }, [=] { who->setVisible(who->isHidden()); });
	return root;
}

}

QJsonObject ChatWindow::State::channelRow() const {
	return channelChat() ? obj(conversation, "channel") : QJsonObject();
}

// New messages of a channel are only fetched while the window is open.
void ChatWindow::State::watchChannels() {
	const auto watched = online && feedback.supported && w->isVisible() && !w->isMinimized();
	if (watched == channel.watched || !obj(inbox, "removed").isEmpty()) return;
	channel.watched = watched;
	if (online && feedback.supported) send(u"channels_watch"_q, {{ u"on"_q, watched }});
}

void ChatWindow::State::removeChannel(const QString &ref) {
	if (!confirm(tr("Remove %1 from your chats?").arg(str(contact(ref), "title")),
		tr("The others in the channel keep it. You can add it again with its code."), tr("Remove"))) return;
	send(u"channel_remove"_q, {{ u"channel_id"_q, ref.section(u':', 1) }});
}

void ChatWindow::State::addChannel(const QString &link, const QString &name) {
	if (!confirm(tr("Join %1?").arg(name), tr("You can read everything in this channel and write in it too."), tr("Join"))) return;
	send(u"channel_add"_q, {{ u"link"_q, link }}, [=, this](bool ok, QJsonObject result) {
		if (!ok) return;
		search->clear();
		chooseFolder();
		if (const auto key = str(result, "id"); !key.isEmpty()) open(u"channel:"_q + key, false, {{ u"title"_q, name }});
	});
}

QString ChatWindow::State::answerTitle(const QJsonObject &person) {
	const auto name = str(person, "name").isEmpty() ? str(person, "friends_id") : str(person, "name");
	return (str(person, "conversation_id").isEmpty() ? tr("Add %1 to answer") : tr("Message %1")).arg(name);
}

// The person who sent feedback, where they said they can be answered.
void ChatWindow::State::channelAnswer(const QJsonObject &person) {
	const auto chat = str(person, "conversation_id");
	if (!chat.isEmpty()) return open(chat, false, contact(chat));
	if (const auto id = str(person, "friends_id"); !id.isEmpty()) addFriends(id);
}

// What can be chosen for a message: done, open again, or nothing.
QString ChatWindow::State::channelMark(const QJsonObject &item) const {
	if (!flag(channelRow(), "can_mark") || flag(item, "mark")) return {};
	return obj(item, "done").isEmpty() ? u"mark_done"_q : u"mark_open"_q;
}

// Below the words of a message: where feedback came from, how to answer it, and that it is done.
QWidget *ChatWindow::State::channelNote(const QJsonObject &item) {
	const auto from = obj(item, "feedback");
	const auto done = obj(item, "done");
	if (from.isEmpty() && done.isEmpty()) return nullptr;
	const auto root = new QWidget();
	const auto box = new QVBoxLayout(root);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::unit);
	if (!from.isEmpty()) {
		const auto app = obj(from, "app");
		const auto system = str(from, "system");
		box->addWidget(label(joined({ (u"SZ Chat "_q + str(app, "version")).trimmed(),
			system.isEmpty() ? str(app, "platform") : system, str(from, "device"), str(from, "screen") }), u"meta"_q, true));
		if (const auto person = obj(from, "contact"); !str(person, "friends_id").isEmpty()) {
			box->addWidget(control(u"answerFeedback"_q, answerTitle(person), [=, this] { channelAnswer(person); }), 0, Qt::AlignLeft);
		}
	}
	if (!done.isEmpty()) box->addWidget(doneNote(done));
	return root;
}

void ChatWindow::State::showOpenOnly(bool on) {
	if (!channelChat() || channel.open == on) return;
	stop(jump.token);
	jump = {};
	stop(chatToken);
	highlighted.clear();
	picked.keys.clear();
	channel.open = on;
	channel.filter->setChecked(on);
	conversation[u"items"_q] = QJsonArray();
	conversation[u"channel"_q] = QJsonObject{ { u"can_mark"_q, true }, { u"loading"_q, true } };
	refreshThread();
	chatToken = host->subscribe(u"conversation"_q, {{ u"conversation_id"_q, id }, { u"open"_q, on }});
}

void ChatWindow::State::sendMark(const QString &item, bool done, const QString &text) {
	auto fields = QJsonObject{ { u"channel_id"_q, id.section(u':', 1) }, { u"item"_q, item }, { u"done"_q, done } };
	if (!text.isEmpty()) fields.insert(u"text"_q, text);
	send(u"channel_done"_q, fields);
}

void ChatWindow::State::markInChannel(const QJsonObject &item) {
	const auto entry = itemKey(item);
	const auto chat = id;
	if (channelMark(item) == u"mark_open") return sendMark(entry, false, {});
	if (channelMark(item).isEmpty() || dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"doneDialog"_q);
	popup->setWindowTitle(tr("Mark as done"));
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto text = new QLineEdit();
	text->setObjectName(u"doneText"_q);
	text->setPlaceholderText(tr("In which version? (optional)"));
	text->setAccessibleName(tr("In which version? (optional)"));
	box->addWidget(text);
	box->addWidget(label(tr("Everyone in this channel sees this."), u"meta"_q, true));
	const auto row = new QHBoxLayout();
	row->addStretch();
	row->addWidget(control(u"cancelDone"_q, tr("Cancel"), [popup] { popup->reject(); }));
	const auto go = button(tr("Mark as done"), u"confirmDone"_q, u"primary"_q);
	row->addWidget(go);
	box->addLayout(row);
	const auto words = [=] { return text->text().simplified(); };
	connect(text, &QLineEdit::textChanged, popup, [=] {
		// As long as the text is too long, it can’t be sent.
		go->setEnabled(words().toUcs4().size() <= kMarkText);
	});
	const auto finish = [=, this] {
		if (!go->isEnabled()) return;
		const auto said = words();
		popup->accept();
		if (id == chat) sendMark(entry, true, said);
	};
	connect(go, &QPushButton::clicked, popup, finish);
	connect(text, &QLineEdit::returnPressed, popup, finish);
	popup->show();
	text->setFocus();
}

// A channel takes pictures only up to a certain size. They are made smaller one after the other, so that the window
// goes on working meanwhile. The files are gone once nobody holds their folder.
void ChatWindow::State::channelPictures(const QStringList &paths, std::function<void(QJsonArray, PictureFolder)> done,
		QJsonArray ready, PictureFolder folder) {
	if (!folder) folder = std::make_shared<QTemporaryDir>();
	if (ready.size() == paths.size()) return done(ready, folder);
	const auto path = paths[ready.size()];
	auto image = ChatPreview::chosen(path, kPictureSide);
	if (!image.isNull() && image.hasAlphaChannel()) {
		// JPEG has no transparency. Without this it becomes black.
		auto flat = QImage(image.size(), QImage::Format_RGB32);
		flat.fill(Qt::white);
		QPainter(&flat).drawImage(QRect(QPoint(), image.size()), image);
		image = flat;
	}
	const auto stored = folder->filePath(u"%1.jpg"_q.arg(ready.size()));
	if (image.isNull() || !storePicture(image, stored)) {
		notify(tr("SZ Chat can’t send %1. Remove it and choose another picture.").arg(QFileInfo(path).fileName()));
		return done({}, folder);
	}
	ready.append(QJsonObject{ { u"path"_q, stored } });
	QTimer::singleShot(0, this, [=, this] { channelPictures(paths, done, ready, folder); });
}
