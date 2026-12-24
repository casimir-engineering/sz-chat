#include "ChatWindowState.h"
#include "ChatCallPanel.h"

#include <QtCore/QBuffer>
#include <QtCore/QChildEvent>
#include <QtCore/QLocale>
#include <QtCore/QSettings>
#include <QtCore/QTemporaryFile>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QMessageBox>

#ifdef Q_OS_MACOS
#include <CoreFoundation/CoreFoundation.h>

// Its header also declares a struct named label.
extern "C" int sysctlbyname(const char *, void *, size_t *, void *, size_t);
#elif defined(Q_OS_WIN)
#include "WinFiles.h"
#endif

using namespace ChatUi;

namespace {

constexpr auto kPictureBytes = 1500 * 1024;
constexpr auto kTextLimit = 8000;

class FeedbackButton final : public QPushButton {
public:
	FeedbackButton() {
		ChatHide::plain(this);
	}

protected:
	void paintEvent(QPaintEvent *event) override {
		if (!ChatHide::taking()) QPushButton::paintEvent(event);
	}

};

QByteArray encoded(QImage image) {
	image.setDevicePixelRatio(1.);
	for (;;) {
		for (const auto quality : { 90, 80, 65 }) {
			auto bytes = QByteArray();
			auto buffer = QBuffer(&bytes);
			if (!buffer.open(QIODevice::WriteOnly) || !image.save(&buffer, "JPEG", quality)) return {};
			if (bytes.size() <= kPictureBytes) return bytes;
		}
		image = image.scaled(image.size() * 3 / 4, Qt::KeepAspectRatio, Qt::SmoothTransformation);
	}
}

// Which app, system and computer this came from.
void addDevice(QJsonObject &fields) {
	fields.insert(u"system"_q, QSysInfo::prettyProductName());
#ifdef Q_OS_MACOS
	char model[64] = {};
	auto size = sizeof(model) - 1;
	if (!::sysctlbyname("hw.model", model, &size, nullptr, 0)) fields.insert(u"device"_q, QString::fromLatin1(model));
	const auto build = CFBundleGetValueForInfoDictionaryKey(CFBundleGetMainBundle(), kCFBundleVersionKey);
	if (build && CFGetTypeID(build) == CFStringGetTypeID()) {
		fields.insert(u"build"_q, QString::fromCFString(static_cast<CFStringRef>(build)));
	}
#elif defined(Q_OS_WIN)
	if (const auto model = WinFiles::model(); !model.isEmpty()) fields.insert(u"device"_q, model);
	fields.insert(u"build"_q, QString::number(SZCHAT_BUILD));
#endif
}

QPixmap preview(const QImage &image, QSize limit, qreal ratio) {
	const auto size = image.deviceIndependentSize().toSize().scaled(limit, Qt::KeepAspectRatio);
	auto result = QPixmap(size * ratio);
	result.setDevicePixelRatio(ratio);
	result.fill(Qt::transparent);
	auto p = QPainter(&result);
	p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
	auto shape = QPainterPath();
	shape.addRoundedRect(QRect(QPoint(), size), st::gap, st::gap);
	p.setClipPath(shape);
	p.drawImage(QRect(QPoint(), size), image.scaled(size * ratio, Qt::IgnoreAspectRatio, Qt::SmoothTransformation));
	return result;
}

}

QPushButton *ChatWindow::State::feedbackButton() {
	const auto result = new FeedbackButton();
	result->setAutoDefault(false);
	result->setCursor(Qt::PointingHandCursor);
	result->setObjectName(u"feedback"_q);
	result->setProperty("kind", u"icon"_q);
	result->setAccessibleName(tr("Send feedback"));
	result->setToolTip(tr("Send feedback"));
	result->setFixedSize(st::button, st::button);
	result->setIconSize({ st::icon, st::icon });
	setIcon(result, u"feedback"_q, palette);
	connect(result, &QPushButton::clicked, this, &State::giveFeedback);
	feedback.buttons.append(result);
	showFeedbackButtons();
	return result;
}

void ChatWindow::State::showFeedbackButtons() {
	const auto shown = feedback.supported && QSettings().value(u"feedback/button"_q, true).toBool();
	feedback.buttons.removeAll(nullptr);
	for (const auto &button : std::as_const(feedback.buttons)) button->setVisible(shown);
}

// A dialog covers the window and its button, so it has one beside its own buttons. Alone it would only float there.
// The helper takes the file from here and deletes it.
QString ChatWindow::State::storedPicture(const QImage &image) {
	const auto bytes = encoded(image);
	auto file = QTemporaryFile(QDir::tempPath() + u"/szchat-feedback-XXXXXX.jpg"_q);
	if (bytes.isEmpty() || !file.open() || file.write(bytes) != bytes.size() || !file.flush()) return {};
	file.setAutoRemove(false);
	return file.fileName();
}

bool ChatWindow::State::eventFilter(QObject *object, QEvent *event) {
	if (object == w && event->type() == QEvent::ChildPolished) {
		const auto popup = qobject_cast<QDialog*>(static_cast<QChildEvent*>(event)->child());
		if (popup && popup != feedback.sheet && !qobject_cast<QMessageBox*>(popup)
			&& !qobject_cast<QFileDialog*>(popup)) addFeedbackButton(popup);
	}
	if ((object == thread || object == channel.page) && (event->type() == QEvent::DragEnter || event->type() == QEvent::Drop)) {
		const auto drop = static_cast<QDropEvent*>(event);
		const auto taken = takeFiles(drop->mimeData(), event->type() == QEvent::Drop);
		if (taken) drop->acceptProposedAction();
		return taken;
	}
	if (object == composer && event->type() == QEvent::KeyPress && mentions.box->isVisible()) {
		const auto key = static_cast<QKeyEvent*>(event)->key();
		if (key == Qt::Key_Up || key == Qt::Key_Down) {
			const auto count = mentions.box->count();
			mentions.box->setCurrentRow((mentions.box->currentRow() + (key == Qt::Key_Up ? count - 1 : 1)) % count);
			return true;
		}
		if (key == Qt::Key_Tab) {
			takeSuggestion();
			return true;
		}
	}
	return QObject::eventFilter(object, event);
}

void ChatWindow::State::addFeedbackButton(QDialog *popup) {
	const auto box = qobject_cast<QVBoxLayout*>(popup->layout());
	if (!box || !box->count()) return;
	const auto last = box->itemAt(box->count() - 1);
	auto row = qobject_cast<QHBoxLayout*>(last->layout());
	if (!row) {
		const auto done = qobject_cast<QPushButton*>(last->widget());
		if (!done) return;
		row = new QHBoxLayout();
		delete box->takeAt(box->count() - 1);
		box->addLayout(row);
		row->addStretch();
		row->addWidget(done);
	}
	const auto button = feedbackButton();
	row->insertWidget(0, button);
	button->setVisible(!button->isHidden());
}

QString ChatWindow::State::screenName() const {
	auto result = QString();
	if (!currentCall.isEmpty() && !compact) result = u"Call"_q;
	else if (sidebar->currentIndex()) result = u"Search"_q;
	else if (pages->currentWidget() == thread) result = grouped || flag(conversation, "group") ? u"Group chat"_q : u"Chat"_q;
	else if (pages->currentWidget() == channel.page) result = u"Channel"_q;
	else if (pages->currentWidget() == profilePage) result = u"My profile"_q;
	else if (pages->currentWidget() == assistantPage) result = u"Assistant"_q;
	else if (pages->currentWidget() == adding.page) result = u"Add friends"_q;
	else result = u"Chats"_q;
	// A preview has a file’s name as its title.
	if (dialog && dialog->isVisible() && ChatHide::own(dialog->windowTitle())) {
		result += u" · "_q + dialog->windowTitle();
	}
	return result;
}

void ChatWindow::State::giveFeedback() {
	if (feedback.sheet) return;
	const auto picture = ChatHide::take(w);
	const auto screen = screenName();
	const auto parent = QApplication::activeModalWidget();
	const auto popup = new QDialog(parent ? parent : w);
	feedback.sheet = popup;
	popup->setObjectName(u"feedbackSheet"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Send feedback"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::columnWidth + st::margin);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto view = label({});
	view->setObjectName(u"feedbackPicture"_q);
	view->setAlignment(Qt::AlignCenter);
	view->setAccessibleName(tr("Screenshot"));
	box->addWidget(view);
	const auto text = new QPlainTextEdit();
	text->setObjectName(u"feedbackText"_q);
	text->setAccessibleName(tr("What went wrong, or what would you like?"));
	text->setPlaceholderText(tr("What went wrong, or what would you like?"));
	text->setTabChangesFocus(true);
	text->setFixedHeight(st::avatar * 2);
	text->setStyleSheet(u"background:%1;border-radius:%2px;padding:%3px;"_q
		.arg(palette.wash.name()).arg(st::radius).arg(st::gap));
	box->addWidget(text);
	const auto choices = new QVBoxLayout();
	choices->setSpacing(st::gap);
	box->addLayout(choices);
	const auto include = settingCheck(choices, u"feedbackPictureOn"_q, tr("Include screenshot"), true);
	const auto hide = settingCheck(choices, u"feedbackHide"_q, tr("Hide messages and names"), true);
	const auto answer = settingCheck(choices, u"feedbackAnswer"_q,
		tr("You can answer me (sends your name and Friends ID)"), false);
	box->addWidget(label(tr("This goes to the people who make SZ Chat, with the screen you were on, your language, "
		"your Mac model, and your SZ Chat and macOS versions."),
		u"meta"_q, true));
	const auto problem = label({}, u"warning"_q, true);
	problem->setObjectName(u"feedbackProblem"_q);
	problem->hide();
	box->addWidget(problem);
	const auto row = new QHBoxLayout();
	row->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelFeedback"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	row->addWidget(cancel);
	const auto send = button(tr("Send"), u"sendFeedback"_q, u"primary"_q);
	row->addWidget(send);
	box->addLayout(row);
	const auto fit = [=] {
		box->activate();
		popup->setFixedHeight(box->totalHeightForWidth(popup->width()));
	};
	const auto update = [=] {
		view->setVisible(include->isChecked());
		hide->setEnabled(include->isChecked());
		if (include->isChecked()) {
			const auto shown = preview(hide->isChecked() ? picture.hidden : picture.open,
				{ st::columnWidth - st::margin, st::sideMin }, popup->devicePixelRatioF());
			view->setPixmap(shown);
			view->setFixedHeight(qRound(shown.deviceIndependentSize().height()));
		}
		const auto length = text->toPlainText().trimmed().toUcs4().size();
		send->setEnabled(length <= kTextLimit && (length || include->isChecked()));
		problem->setVisible(length > kTextLimit);
		if (length > kTextLimit) problem->setText(tr("Shorten your text to 8,000 characters."));
		fit();
	};
	for (const auto check : { include, hide }) {
		connect(check, &QCheckBox::toggled, popup, update);
	}
	connect(text, &QPlainTextEdit::textChanged, popup, update);
	update();
	connect(send, &QPushButton::clicked, popup, [=, this] {
		const auto fail = [=](const QString &message) {
			problem->setText(message);
			problem->show();
			fit();
		};
		if (!online) {
			fail(tr("SZ Chat is still starting. Try again in a moment."));
			return;
		}
		auto fields = QJsonObject{
			{ u"text"_q, text->toPlainText().trimmed() },
			{ u"screen"_q, screen },
			{ u"language"_q, QLocale().bcp47Name() },
			{ u"hidden"_q, hide->isChecked() },
			{ u"contact"_q, answer->isChecked() },
		};
		addDevice(fields);
		auto path = QString();
		if (include->isChecked()) {
			path = storedPicture(hide->isChecked() ? picture.hidden : picture.open);
			if (path.isEmpty()) {
				fail(tr("Couldn’t add the screenshot. Turn it off to send your text."));
				return;
			}
			fields.insert(u"image_path"_q, path);
		}
		popup->setEnabled(false);
		this->send(u"feedback_send"_q, fields, [=, this, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject) {
			if (!ok && !path.isEmpty()) QFile::remove(path);
			if (!guard) return;
			guard->setEnabled(true);
			if (!ok) {
				fail(tr("Couldn’t send this. Try again."));
				return;
			}
			guard->accept();
			notify(tr("Thank you. Your feedback is on its way."));
		});
	});
	popup->show();
	text->setFocus();
}

void ChatWindow::State::feedbackSettings(QVBoxLayout *box, QDialog *popup) {
	if (!feedback.supported) return;
	box->addWidget(label(tr("Feedback"), u"section"_q));
	const auto shown = settingCheck(box, u"feedbackButton"_q, tr("Feedback button"),
		QSettings().value(u"feedback/button"_q, true).toBool());
	connect(shown, &QCheckBox::toggled, popup, [this](bool on) {
		QSettings().setValue(u"feedback/button"_q, on);
		showFeedbackButtons();
	});
	box->addWidget(control(u"giveFeedback"_q, tr("Send feedback"), [this] { giveFeedback(); }), 0, Qt::AlignLeft);
}
