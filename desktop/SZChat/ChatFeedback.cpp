#include "ChatWindowState.h"
#include "ChatCallPanel.h"

#include <QtCore/QBuffer>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QLocale>
#include <QtCore/QMimeData>
#include <QtCore/QSettings>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtGui/QShortcut>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QDialogButtonBox>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QMenu>

#ifdef Q_OS_MACOS
#include <CoreFoundation/CoreFoundation.h>

// Its header also declares a struct named label.
extern "C" int sysctlbyname(const char *, void *, size_t *, void *, size_t);
#elif defined(Q_OS_WIN) || defined(Q_OS_LINUX)
#include "WinFiles.h"
#endif

using namespace ChatUi;

namespace {

constexpr auto kPictureBytes = 1500 * 1024;
constexpr auto kTextLimit = 8000;

class FeedbackText final : public QPlainTextEdit {
public:
	using QPlainTextEdit::QPlainTextEdit;
	QImage pasted;
	std::function<void()> usePicture;
	std::function<void()> failed;

protected:
	bool canInsertFromMimeData(const QMimeData *data) const override {
		return data->hasImage() || !imageFile(data).isEmpty() || QPlainTextEdit::canInsertFromMimeData(data);
	}

	void insertFromMimeData(const QMimeData *data) override {
		// A file copied from the desktop can have its icon on the clipboard too.
		const auto path = imageFile(data);
		if (path.isEmpty() && (!data->hasImage() || data->hasUrls())) {
			return QPlainTextEdit::insertFromMimeData(data);
		}
		if (!path.isEmpty()) {
			const auto file = QFileInfo(path);
			if (!file.isFile() || file.size() > 64 * 1024 * 1024) return failed();
		}
		auto image = path.isEmpty() ? qvariant_cast<QImage>(data->imageData()) : ChatPreview::chosen(path, 6144, true);
		if (image.isNull()) return failed();
		image.setDevicePixelRatio(1.);
		// Flatten transparency against the same background in the preview and in the JPEG.
		const auto size = image.size().boundedTo(QSize(6144, 6144));
		auto copy = QImage(image.size().scaled(size, Qt::KeepAspectRatio), QImage::Format_RGB32);
		if (copy.isNull()) return failed();
		copy.fill(Qt::white);
		{
			auto painter = QPainter(&copy);
			painter.setRenderHint(QPainter::SmoothPixmapTransform);
			painter.drawImage(copy.rect(), image);
		}
		pasted = std::move(copy);
		usePicture();
	}

private:
	static QString imageFile(const QMimeData *data) {
		const auto urls = data->urls();
		if (urls.size() != 1 || !urls.front().isLocalFile() || !urls.front().host().isEmpty()) return {};
		const auto path = urls.front().toLocalFile();
		return ChatPreview::isPicture(QFileInfo(path).suffix()) ? path : QString();
	}
};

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

// Feedback works wherever the person is, also while a menu or a dialog has the mouse and the keyboard.
class Everywhere final : public QObject {
public:
	Everywhere(QObject *parent, QWidget *window) : QObject(parent), _window(window) {
		qApp->installEventFilter(this);
	}
	std::function<void(QDialog*)> shown;
	std::function<bool(QPoint)> pressed; // Says whether the feedback button is there.
	std::function<bool()> asked;

private:
	bool eventFilter(QObject *object, QEvent *event) override {
		if (event->type() == QEvent::Show) {
			const auto popup = qobject_cast<QDialog*>(object);
			for (auto up = popup ? popup->parentWidget() : nullptr; up; up = up->parentWidget()) {
				if (up == _window) shown(popup);
			}
		} else if (event->type() == QEvent::MouseButtonPress && object->isWidgetType()) {
			const auto popup = QApplication::activePopupWidget();
			const auto place = static_cast<QMouseEvent*>(event)->globalPosition().toPoint();
			if (popup && !inside(place) && pressed(place)) return true;
		} else if (event->type() == QEvent::KeyPress && object->isWidgetType()) {
			const auto key = static_cast<QKeyEvent*>(event);
			if (key->key() == Qt::Key_F && key->modifiers() == (Qt::ControlModifier | Qt::ShiftModifier)
				&& !key->isAutoRepeat()) return asked();
		}
		return false;
	}
	static bool inside(QPoint place) {
		for (const auto top : QApplication::topLevelWidgets()) {
			if (top->isVisible() && top->windowType() == Qt::Popup && top->geometry().contains(place)) return true;
		}
		return false;
	}

	QWidget *_window = nullptr;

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
#elif defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	if (const auto model = WinFiles::model(); !model.isEmpty()) fields.insert(u"device"_q, model);
	fields.insert(u"build"_q, QString::number(SZCHAT_BUILD));
#endif
}

// Nothing can be typed while a menu is open. This hides what is open and says how to bring it back.
std::function<void()> putAway() {
	struct Open {
		QPointer<QWidget> view;
		QPoint place;
	};
	auto menus = QList<Open>();
	while (const auto top = QApplication::activePopupWidget()) {
		menus.prepend({ top, top->pos() });
		top->hide();
		if (top->isVisible() || menus.size() > 8) break;
	}
	return [menus] {
		auto last = static_cast<QMenu*>(nullptr);
		for (const auto &[view, place] : menus) {
			if (!view || (!last && view->parentWidget() && !view->parentWidget()->isVisible())) return;
			if (const auto menu = qobject_cast<QMenu*>(view.data())) {
				menu->popup(place);
				if (last) last->setActiveAction(menu->menuAction());
				last = menu;
			} else if (const auto choice = qobject_cast<QComboBox*>(view->parentWidget());
					choice && view->objectName() != u"longMenu"_q) {
				choice->showPopup();
			} else {
				view->show();
			}
		}
	};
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
	result->setToolTip(tr("Send feedback (%1)").arg(QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F).toString(QKeySequence::NativeText)));
	result->setFixedSize(st::button, st::button);
	result->setIconSize({ st::icon, st::icon });
	setIcon(result, u"feedback"_q, palette);
	connect(result, &QPushButton::clicked, this, [this] { giveFeedback(); });
	feedback.buttons.append(result);
	showFeedbackButtons();
	return result;
}

void ChatWindow::State::showFeedbackButtons() {
	const auto shown = feedback.supported && QSettings().value(u"feedback/button"_q, true).toBool();
	feedback.buttons.removeAll(nullptr);
	for (const auto &button : std::as_const(feedback.buttons)) button->setVisible(shown);
}

bool ChatWindow::State::storePicture(const QImage &image, const QString &path) {
	const auto bytes = encoded(image);
	auto file = QFile(path);
	return !bytes.isEmpty() && file.open(QIODevice::WriteOnly)
		&& file.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner) && file.write(bytes) == bytes.size() && file.flush();
}

bool ChatWindow::State::eventFilter(QObject *object, QEvent *event) {
	if ((object == thread || object == assistantHistoryView) && object && (event->type() == QEvent::DragEnter || event->type() == QEvent::Drop)) {
		const auto drop = static_cast<QDropEvent*>(event);
		const auto last = event->type() == QEvent::Drop;
		const auto taken = object == thread ? takeFiles(drop->mimeData(), last) : takeAdded(drop->mimeData(), last);
		if (taken) drop->acceptProposedAction();
		return taken;
	}
	if (object == composer && event->type() == QEvent::KeyPress && mentions.box->isVisible() && mentions.box->currentItem()) {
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

// A dialog covers the window and its button, so it has one beside its own buttons. Alone it would only float there.
void ChatWindow::State::addFeedbackButton(QDialog *popup) {
	if (popup == feedback.sheet || qobject_cast<QFileDialog*>(popup) || popup->findChild<QPushButton*>(u"feedback"_q)) return;
	const auto button = feedbackButton();
	const auto wanted = !button->isHidden();
	const auto box = qobject_cast<QVBoxLayout*>(popup->layout());
	auto row = static_cast<QBoxLayout*>(nullptr);
	if (const auto choices = popup->findChild<QDialogButtonBox*>()) {
		row = qobject_cast<QBoxLayout*>(choices->layout());
	} else if (box && box->count()) {
		const auto last = box->itemAt(box->count() - 1);
		row = qobject_cast<QHBoxLayout*>(last->layout());
		if (!row && last->widget()) row = qobject_cast<QHBoxLayout*>(last->widget()->layout());
		if (const auto done = qobject_cast<QPushButton*>(last->widget())) {
			const auto beside = new QHBoxLayout();
			delete box->takeAt(box->count() - 1);
			box->addLayout(beside);
			beside->addStretch();
			beside->addWidget(done);
			row = beside;
		}
	}
	const auto fixed = popup->minimumHeight() == popup->maximumHeight();
	if (!row) {
		if (!box) return button->deleteLater();
		row = new QHBoxLayout();
		row->addStretch();
		box->addLayout(row);
	}
	row->insertWidget(0, button);
	button->setVisible(wanted);
	popup->layout()->activate();
	if (!fixed || !box) return;
	// Without a text that wraps there is no such height. As high as nothing, it would never show and still be in the way.
	const auto high = box->totalHeightForWidth(popup->width());
	popup->setFixedHeight(high > 0 ? high : popup->height() + button->height() + box->spacing());
}

void ChatWindow::State::setupFeedback() {
	const auto everywhere = new Everywhere(this, w);
	everywhere->shown = [this](QDialog *popup) { addFeedbackButton(popup); };
	everywhere->asked = [this] {
		if (!feedback.supported || (feedback.sheet && !feedback.held)) return false;
		giveFeedback();
		return true;
	};
	everywhere->pressed = [this](QPoint place) {
		const auto front = QApplication::activeModalWidget();
		for (const auto &button : std::as_const(feedback.buttons)) {
			if (!button || !button->isVisible() || button->window() != (front ? front : w)
				|| !button->rect().contains(button->mapFromGlobal(place))) continue;
			giveFeedback();
			return true;
		}
		return false;
	};
}

QString ChatWindow::State::screenName() const {
	auto result = QString();
	if (!currentCall.isEmpty() && !compact) result = u"Call"_q;
	else if (sidebar->currentIndex()) result = u"Search"_q;
	else if (pages->currentWidget() == thread) result = channelChat() ? u"Channel"_q : grouped || flag(conversation, "group") ? u"Group chat"_q : u"Chat"_q;
	else if (pages->currentWidget() == profilePage) result = u"My profile"_q;
	else if (pages->currentWidget() == assistantPage) result = u"Assistant"_q;
	else if (pages->currentWidget() == adding.page) result = u"Add friends"_q;
	else if (pages->currentWidget() == info.page) result = info.ref.startsWith(u"channel:"_q) ? u"Channel info"_q
		: info.page->findChild<QWidget*>(u"friendInfo"_q) ? u"Contact info"_q : u"Group info"_q;
	else result = u"Chats"_q;
	// A preview has a file’s name as its title, and a question has none.
	const auto front = QApplication::activeModalWidget();
	if (front && !front->windowTitle().isEmpty() && ChatHide::own(front->windowTitle())) {
		result += u" · "_q + front->windowTitle();
	}
	if (QApplication::activePopupWidget()) result += u" · menu"_q;
	return result;
}

void ChatWindow::State::giveFeedback(const QString &words) {
	if (feedback.sheet) {
		// A call put the form aside. It comes back with its text.
		if (std::exchange(feedback.held, false)) feedback.sheet->show();
		return;
	}
	const auto picture = ChatHide::take(w);
	const auto screen = screenName();
	const auto parent = QApplication::activeModalWidget();
	const auto reopen = putAway();
	const auto popup = new QDialog(parent ? parent : w);
	feedback.sheet = popup;
	connect(popup, &QDialog::finished, w, [reopen] { QTimer::singleShot(0, qApp, reopen); });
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
	const auto text = new FeedbackText(words);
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
	const auto visible = label(tr("Names and messages in pasted pictures stay visible."), u"meta"_q, true);
	choices->addWidget(visible);
	const auto restore = button(tr("Use the original screenshot"), u"feedbackRestore"_q);
	choices->addWidget(restore, 0, Qt::AlignLeft);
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
	for (const auto key : { Qt::Key_Return, Qt::Key_Enter }) {
		const auto shortcut = new QShortcut(QKeySequence(Qt::CTRL | key), popup);
		shortcut->setAutoRepeat(false);
		connect(shortcut, &QShortcut::activated, send, &QPushButton::click);
	}
	send->setToolTip(QKeySequence(Qt::CTRL | Qt::Key_Return).toString(QKeySequence::NativeText));
	box->addLayout(row);
	const auto fit = [=] {
		box->activate();
		popup->setFixedHeight(box->totalHeightForWidth(popup->width()));
	};
	const auto selected = [=] {
		return !text->pasted.isNull() ? text->pasted : hide->isChecked() ? picture.hidden : picture.open;
	};
	const auto validate = [=] {
		const auto length = text->toPlainText().trimmed().toUcs4().size();
		send->setEnabled(length <= kTextLimit && (length || include->isChecked()));
		problem->setVisible(length > kTextLimit);
		if (length > kTextLimit) problem->setText(tr("Shorten your text to 8,000 characters."));
		fit();
	};
	const auto update = [=] {
		const auto own = !text->pasted.isNull();
		hide->setVisible(!own);
		visible->setVisible(own && include->isChecked());
		restore->setVisible(own && include->isChecked());
		view->setVisible(include->isChecked());
		hide->setEnabled(include->isChecked());
		if (include->isChecked()) {
			const auto shown = preview(selected(),
				{ st::columnWidth - st::margin, st::sideMin }, popup->devicePixelRatioF());
			view->setPixmap(shown);
			view->setFixedHeight(qRound(shown.deviceIndependentSize().height()));
		}
		validate();
	};
	for (const auto check : { include, hide }) {
		connect(check, &QCheckBox::toggled, popup, update);
	}
	text->failed = [=] {
		problem->setText(tr("Couldn’t paste this picture. Try another one."));
		problem->show();
		fit();
	};
	text->usePicture = [=] {
		if (include->isChecked()) update();
		else include->setChecked(true);
	};
	connect(restore, &QPushButton::clicked, popup, [=] {
		text->pasted = {};
		update();
		text->setFocus();
	});
	connect(text, &QPlainTextEdit::textChanged, popup, validate);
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
			{ u"hidden"_q, text->pasted.isNull() && hide->isChecked() },
			{ u"contact"_q, answer->isChecked() },
		};
		addDevice(fields);
		auto path = QString();
		if (include->isChecked()) {
			// The helper takes the file from here and deletes it.
			path = QDir::tempPath() + u"/szchat-feedback-"_q + token() + u".jpg"_q;
			if (!storePicture(selected(), path)) {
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
