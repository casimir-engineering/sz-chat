#include "ChatImageScan.h"
#include "ChatWindowState.h"

#include <QtCore/QTimer>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>
#include <QtWidgets/QGridLayout>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QStyle>

#include <memory>

using namespace ChatUi;

namespace {

constexpr auto kQuiet = 4; // The white around a code that cameras need, in its squares.
constexpr auto kLargest = 177; // Squares along a side of the largest QR code there is.
constexpr auto kSign = 40;
constexpr auto kPatience = 5000;

}

// The squares as the library gave them. Nothing if they aren’t a code.
QImage ChatUi::squaresPicture(const QJsonObject &code, int side) {
	const auto size = code[u"size"].toInt();
	const auto bits = QByteArray::fromBase64(str(code, "squares").toLatin1());
	if (size < 21 || size > kLargest || bits.size() < (size * size + 7) / 8) return {};
	const auto across = size + 2 * kQuiet;
	const auto square = std::max(1, side / across);
	auto result = QImage(across * square, across * square, QImage::Format_RGB32);
	result.fill(Qt::white);
	auto p = QPainter(&result);
	for (auto i = 0; i != size * size; ++i) {
		if (uchar(bits[i / 8]) & (0x80 >> (i % 8))) {
			p.fillRect((i % size + kQuiet) * square, (i / size + kQuiet) * square, square, square, Qt::black);
		}
	}
	return result;
}

// One of the library’s answers about who somebody is. `round`: which words were on the page.
QPushButton *ChatWindow::State::checkButton(const QJsonObject &action, const QString &ref, const QString &round) {
	const auto command = str(action, "action");
	auto fields = QJsonObject{ { u"conversation_id"_q, ref } };
	auto called = command;
	if (command == u"scan_answer") {
		const auto yes = flag(action, "yes");
		fields.insert(u"yes"_q, yes);
		called += yes ? u"-yes"_q : u"-no"_q;
	} else if (command == u"compare_answer") {
		const auto same = flag(action, "same");
		fields.insert(u"round"_q, round);
		fields.insert(u"same"_q, same);
		called += same ? u"-same"_q : u"-different"_q;
	} else if (command != u"compare_again") {
		return nullptr;
	}
	const auto result = button(str(action, "label"), called, str(action, "style") == u"primary" ? u"primary"_q : QString());
	result->setAutoDefault(false); // Return alone must not settle whether it is them.
	connect(result, &QPushButton::clicked, this, [=, this] {
		if (!online) return;
		result->setEnabled(false);
		send(command, fields, [guard = QPointer<QPushButton>(result)](bool ok, QJsonObject) {
			if (!ok && guard) guard->setEnabled(true);
		});
	});
	return result;
}

// “Did Ben just scan your code?”
QWidget *ChatWindow::State::scanQuestion(const QJsonObject &question) {
	const auto card = panel(u"card"_q);
	card->setAccessibleName(str(question, "title"));
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::inset, st::inset, st::inset, st::inset);
	box->setSpacing(st::gap);
	box->addWidget(ChatHide::personal(label(legible(str(question, "title")), u"title"_q, true)));
	box->addWidget(ChatHide::personal(label(legible(str(question, "text")), {}, true)));
	const auto row = new QHBoxLayout();
	row->addStretch();
	const auto answers = question[u"actions"].toArray();
	// The one that matters stands on the right, as in every other question.
	for (auto i = answers.size(); i-- > 0;) {
		if (const auto one = checkButton(answers[i].toObject(), str(question, "conversation_id"))) row->addWidget(one);
	}
	box->addLayout(row);
	return card;
}

// The code goes with everything the reader found in it: the library knows from that whose it is.
void ChatWindow::State::scannedPerson(const ChatImageScan::Code &code, bool camera, const QString &ref) {
	auto fields = QJsonObject{ { u"text"_q, code.text }, { u"camera"_q, camera } };
	if (!code.raw.isEmpty()) fields.insert(u"raw"_q, QString::fromLatin1(code.raw.toBase64()));
	if (!ref.isEmpty()) fields.insert(u"conversation_id"_q, ref);
	send(u"scan_contact"_q, fields, [=, this](bool ok, QJsonObject found) {
		if (!ok) return;
		const auto result = str(found, "result");
		if (result == u"new") return addFriends(str(found, "friends_id"));
		if (result == u"friend" && ref.isEmpty()) {
			// Somebody they know already: nothing to say, the chat is what they looked for.
			QTimer::singleShot(0, this, [=, this, chat = str(found, "conversation_id")] { if (online) openChat(chat); });
			return;
		}
		const auto heading = str(found, "title");
		if (heading.isEmpty()) return;
		const auto body = str(found, "text");
		if (body.isEmpty()) return notify(heading);
		// Not from in here: nothing would arrive from the library as long as somebody reads this.
		QTimer::singleShot(0, this, [=, this] {
			if (!online) return;
			auto box = QMessageBox(w);
			box.setOption(QMessageBox::Option::DontUseNativeDialog);
			box.setObjectName(u"scanResult"_q);
			box.setTextFormat(Qt::PlainText);
			if (result == u"wrong") box.setIcon(QMessageBox::Warning);
			box.setText(legible(heading));
			box.setInformativeText(legible(body));
			box.addButton(QMessageBox::Ok);
			box.exec();
			if (online && ref.isEmpty() && result == u"checked") openChat(str(found, "conversation_id"));
		});
	});
}

// Three words that both people see at the same time. Being on this page is what the other one’s app waits for.
void ChatWindow::State::comparePage(const QString &ref) {
	if (dialog || !online || !checks.supported || ref.isEmpty()) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"comparePage"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setWindowTitle(tr("Compare"));
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto title = ChatHide::personal(label({}, u"title"_q, true));
	title->setObjectName(u"compareTitle"_q);
	box->addWidget(title);
	const auto text = ChatHide::personal(label({}, {}, true));
	text->setObjectName(u"compareText"_q);
	box->addWidget(text);
	const auto words = new QWidget();
	const auto rows = new QGridLayout(words);
	rows->setContentsMargins(0, st::gap, 0, st::gap);
	rows->setHorizontalSpacing(st::margin);
	rows->setVerticalSpacing(st::gap);
	rows->setColumnStretch(1, 1);
	box->addWidget(words);
	const auto foot = new QHBoxLayout();
	const auto close = control(u"closeCompare"_q, tr("Close"), [popup] { popup->reject(); });
	close->setAutoDefault(false);
	foot->addWidget(close);
	foot->addStretch();
	const auto answers = new QHBoxLayout();
	foot->addLayout(answers);
	box->addLayout(foot);
	checks.page = [=, this, shown = QJsonObject(), guard = QPointer<QDialog>(popup)](const QJsonObject &data) mutable {
		if (!guard || str(data, "conversation_id") != ref || data == shown) return;
		shown = data;
		title->setText(legible(str(data, "title")));
		const auto grave = str(data, "state") == u"different";
		if (title->property("kind").toString() != (grave ? u"alarm"_q : u"title"_q)) {
			title->setProperty("kind", grave ? u"alarm"_q : u"title"_q);
			title->style()->unpolish(title);
			title->style()->polish(title);
		}
		text->setText(legible(str(data, "text")));
		text->setVisible(!text->text().isEmpty());
		clear(rows);
		auto line = 0;
		for (const auto value : data[u"words"].toArray()) {
			const auto word = value.toObject();
			const auto sign = ChatHide::personal(label(str(word, "emoji")));
			sign->setStyleSheet(u"font-size: %1px;"_q.arg(kSign));
			sign->setAccessibleName(str(word, "name"));
			rows->addWidget(sign, line, 0);
			const auto name = ChatHide::personal(label(legible(str(word, "name")), u"heading"_q, true));
			name->setObjectName(u"compareWord-%1"_q.arg(line));
			rows->addWidget(name, line++, 1);
		}
		words->setVisible(line > 0);
		clear(answers);
		const auto actions = data[u"actions"].toArray();
		for (auto i = actions.size(); i-- > 0;) {
			if (const auto one = checkButton(actions[i].toObject(), ref, str(data, "round"))) answers->addWidget(one);
		}
		// A wrapped text asks for more room than it needs at this width.
		popup->setFixedHeight(popup->layout()->totalHeightForWidth(popup->width()));
		if (popup->isHidden()) popup->show(); // Never empty.
	};
	connect(popup, &QDialog::finished, this, [this] {
		stop(checks.token);
		checks.page = nullptr;
	});
	// Nobody is on the page while the app is hidden. In front of another app’s call it stays. installAlerts() closes it when
	// the computer is locked.
	connect(qApp, &QGuiApplication::applicationStateChanged, popup, [this](Qt::ApplicationState state) {
		if (state == Qt::ApplicationHidden || state == Qt::ApplicationSuspended) leaveCompare();
	});
	stop(checks.token);
	checks.token = host->subscribe(u"compare"_q, { { u"conversation_id"_q, ref } });
	words->hide();
	QTimer::singleShot(kPatience, popup, [=, this] {
		if (!popup->isHidden()) return;
		popup->reject();
		notify(tr("Couldn’t open this page. Try again."));
	});
}

// The friend sees that somebody is on the page, so it closes where they can’t see it.
void ChatWindow::State::leaveCompare() {
	if (checks.page && dialog) dialog->reject();
}

// Above the message field while a friend waits on that page.
QWidget *ChatWindow::State::buildCompareLine() {
	checks.line = panel(u"compareLine"_q);
	const auto row = new QHBoxLayout(checks.line);
	row->setContentsMargins(st::margin, st::gap, st::inset, st::gap);
	row->setSpacing(st::gap);
	checks.words = ChatHide::personal(label({}, u"name"_q, true));
	row->addWidget(checks.words, 1);
	checks.start = control(u"compareNow"_q, {}, [this] { if (!grouped) comparePage(id); }, true);
	row->addWidget(checks.start);
	checks.line->hide();
	return checks.line;
}

void ChatWindow::State::refreshCompareLine() {
	const auto waiting = checks.supported && !grouped ? obj(conversation, "compare_waiting") : QJsonObject();
	const auto there = str(obj(waiting, "action"), "action") == u"compare";
	if (there) {
		checks.words->setText(legible(str(waiting, "text")));
		checks.start->setText(str(obj(waiting, "action"), "label"));
	}
	checks.line->setVisible(there);
}
