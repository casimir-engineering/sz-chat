#include "ChatSettingsSearch.h"
#include "ChatAgent.h"
#include "ChatWindowState.h"
#include "TelegramUi.h"

#include <QtCore/QVariantAnimation>
#include <QtGui/QAccessible>
#include <QtGui/QKeyEvent>
#include <QtGui/QPainter>
#include <QtGui/QShortcut>
#include <QtGui/QTextLayout>
#include <QtWidgets/QAbstractSpinBox>
#include <QtWidgets/QApplication>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QStackedWidget>
#include <QtWidgets/QStyledItemDelegate>

#include <algorithm>

using namespace ChatUi;

namespace {

constexpr auto kRowHeight = 52;
constexpr auto kIconLeft = 10;
constexpr auto kTextLeft = 44;
constexpr auto kPathRole = Qt::UserRole + 1;
constexpr auto kIconRole = Qt::UserRole + 2;
constexpr auto kFoundRole = Qt::UserRole + 3;
constexpr auto kMarkIn = 150, kMarkFull = 1100, kMarkOut = 400;

struct Word {
	QString text; // As it is compared.
	int from = 0, length = 0; // Where it stands.
};

// “Wi-Fi” is found as wifi, wi and fi.
QList<Word> wordsOf(const QString &text) {
	auto result = QList<Word>();
	const auto add = [&](int from, int to) {
		auto plain = QString();
		for (const auto c : text.mid(from, to - from).normalized(QString::NormalizationForm_KD)) if (c.isLetterOrNumber()) plain.append(c);
		if (!plain.isEmpty()) result.append({ plain.toCaseFolded(), from, to - from });
	};
	const auto inside = [&](int at) { return at < text.size() && (text[at].isLetterOrNumber() || text[at].isMark() || text[at].isSurrogate()); };
	for (auto i = 0; i < text.size();) {
		if (!inside(i)) {
			++i;
			continue;
		}
		const auto from = i;
		auto parts = 1;
		auto start = i;
		while (inside(i) || (i < text.size() && text[i] == u'-' && inside(i + 1))) {
			if (text[i] == u'-') {
				add(start, i);
				start = i + 1;
				++parts;
			}
			++i;
		}
		add(start, i);
		if (parts > 1) add(from, i);
	}
	return result;
}

struct Match {
	bool title = false; // All of the words are in the title.
	int far = 0; // The later one of the other words matched, the less it is meant.
	QList<std::pair<int, int>> found;
};

std::optional<Match> matching(const SettingsEntry &entry, const QList<Word> &typed) {
	const auto title = wordsOf(entry.title), others = wordsOf(entry.words);
	auto result = Match{ .title = true };
	for (const auto &word : typed) {
		const auto begins = [&](const Word &one) { return one.text.startsWith(word.text); };
		if (const auto at = std::find_if(title.begin(), title.end(), begins); at != title.end()) {
			result.found.append({ at->from, std::min(int(word.text.size()), at->length) });
		} else if (const auto at = std::find_if(others.begin(), others.end(), begins); at != others.end()) {
			result.title = false;
			result.far = std::max(result.far, int(at - others.begin()));
		} else {
			return {};
		}
	}
	return result;
}

QString iconFor(const SettingsEntry &entry) {
	switch (entry.place) {
	case SettingsPlace::Settings: return entry.at == u"appearance"_q ? u"night"_q
		: entry.at == u"feedbackButton"_q || entry.at == u"giveFeedback"_q ? u"feedback"_q : u"settings"_q;
	case SettingsPlace::Background: return u"night"_q;
	case SettingsPlace::Profile: return entry.at == u"appUpdate"_q ? u"download"_q : u"me"_q;
	case SettingsPlace::Alerts: return u"notifications"_q;
	case SettingsPlace::Privacy: return u"lock"_q;
	case SettingsPlace::Translation:
	case SettingsPlace::Languages: return u"translate"_q;
	case SettingsPlace::Files: return u"file"_q;
	case SettingsPlace::Devices: return u"devices"_q;
	case SettingsPlace::Apps: return u"app"_q;
	case SettingsPlace::Folders: return u"folder"_q;
	case SettingsPlace::Agent:
	case SettingsPlace::Access: return u"bot"_q;
	case SettingsPlace::Notices: return u"file"_q;
	}
	return u"settings"_q;
}

// The title with the letters that were typed in color, and below it where that is.
class ResultRow final : public QStyledItemDelegate {
public:
	ResultRow(QObject *parent, const Colors *colors) : QStyledItemDelegate(parent), _colors(colors) {
	}

	QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &) const override {
		return { st::sideMin / 2, kRowHeight };
	}

	void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
		p->save();
		p->setRenderHint(QPainter::Antialiasing);
		const auto &box = option.rect;
		if (option.state & (QStyle::State_Selected | QStyle::State_MouseOver)) {
			p->setPen(Qt::NoPen);
			p->setBrush(option.state & QStyle::State_Selected ? _colors->wash : _colors->hover);
			p->drawRoundedRect(box, st::gap, st::gap);
		}
		TelegramUi::icon(index.data(kIconRole).toString(), _colors->muted)
			.paint(p, QRect(box.x() + kIconLeft, box.y() + (box.height() - st::icon) / 2, st::icon, st::icon));
		const auto path = index.data(kPathRole).toString();
		const auto width = box.width() - kTextLeft - st::gap;
		const auto high = QFontMetrics(ChatUi::font(st::text)).height();
		const auto low = path.isEmpty() ? 0 : QFontMetrics(ChatUi::font(st::small)).height();
		const auto top = box.y() + (box.height() - high - low) / 2;
		p->setPen(_colors->text);
		auto line = QTextLayout(QFontMetrics(ChatUi::font(st::text)).elidedText(index.data(Qt::DisplayRole).toString(), Qt::ElideRight, width), ChatUi::font(st::text));
		auto formats = QList<QTextLayout::FormatRange>();
		for (const auto &value : index.data(kFoundRole).toList()) {
			auto format = QTextCharFormat();
			format.setForeground(_colors->ink);
			formats.append({ value.toPoint().x(), value.toPoint().y(), format });
		}
		line.setFormats(formats);
		line.beginLayout();
		line.createLine().setLineWidth(1 << 16);
		line.endLayout();
		line.draw(p, QPointF(box.x() + kTextLeft, top));
		p->setFont(ChatUi::font(st::small));
		p->setPen(_colors->muted);
		p->drawText(QRect(box.x() + kTextLeft, top + high, width, low), Qt::AlignVCenter | Qt::TextSingleLine,
			p->fontMetrics().elidedText(path, Qt::ElideMiddle, width));
		p->restore();
	}

private:
	const Colors *_colors;

};

// Over what was found, for a moment.
class FoundMark final : public QWidget {
public:
	FoundMark(QWidget *target, QColor color) : QWidget(target->parentWidget()), _target(target), _color(color) {
		setObjectName(u"foundSetting"_q);
		setAttribute(Qt::WA_TransparentForMouseEvents);
		ChatHide::plain(this);
		constexpr auto kAll = kMarkIn + kMarkFull + kMarkOut;
		_time.setDuration(kAll);
		_time.setStartValue(TelegramUi::motionEnabled() ? 0. : 1.);
		_time.setKeyValueAt(double(kMarkIn) / kAll, 1.);
		_time.setKeyValueAt(double(kMarkIn + kMarkFull) / kAll, 1.);
		_time.setEndValue(TelegramUi::motionEnabled() ? 0. : 1.);
		connect(&_time, &QVariantAnimation::valueChanged, this, [this] { place(); });
		connect(&_time, &QVariantAnimation::finished, this, &QObject::deleteLater);
		place();
		show();
		raise();
		_time.start();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		auto wash = _color;
		wash.setAlphaF(.2 * _time.currentValue().toDouble());
		p.setPen(Qt::NoPen);
		p.setBrush(wash);
		p.drawRoundedRect(rect(), st::gap, st::gap);
	}

private:
	void place() {
		if (!_target) return hide();
		const auto alone = qobject_cast<QPushButton*>(_target.data());
		auto box = _target->geometry().adjusted(alone ? 0 : -st::gap, alone ? 0 : -st::unit, alone ? 0 : st::gap, alone ? 0 : st::unit);
		// With its words, which stand before it.
		const auto layout = parentWidget()->layout();
		if (!qobject_cast<QAbstractButton*>(_target.data())) box.setLeft((layout ? layout->contentsMargins().left() : 0) - st::gap);
		setGeometry(box & parentWidget()->rect());
		update();
	}

	QPointer<QWidget> _target;
	QColor _color;
	QVariantAnimation _time;

};

QWidget *targetOf(QWidget *in, const SettingsEntry &entry) {
	for (const auto view : in->findChildren<QWidget*>()) {
		if (!view->isVisible()) continue;
		if (entry.at != u"="_q) {
			if (view->objectName() != entry.at) continue;
			return qobject_cast<QAbstractSpinBox*>(view) ? view->parentWidget() : view;
		}
		const auto words = qobject_cast<QLabel*>(view);
		if (words && words->text() == entry.title) return view;
	}
	return nullptr;
}

void say(QObject *about, const QString &text) {
	auto event = QAccessibleAnnouncementEvent(about, text);
	QAccessible::updateAccessibility(&event);
}

}

// Some rows come a moment after their page.
void ChatWindow::State::markSetting(QWidget *in, const SettingsEntry &entry, int left) {
	if (!in || entry.at.isEmpty()) return;
	const auto target = targetOf(in, entry);
	if (!target) {
		if (left > 0) QTimer::singleShot(100, in, [=, this] { markSetting(in, entry, left - 1); });
		return;
	}
	for (auto up = target->parentWidget(); up && up != in->parentWidget(); up = up->parentWidget()) {
		if (const auto area = qobject_cast<QScrollArea*>(up)) area->ensureWidgetVisible(target, 0, st::entry);
	}
	new FoundMark(target, palette.accent);
	say(target, entry.title);
}

// The search above the form of the settings. While there are words in it, what was found takes the place of the form.
void ChatWindow::State::searchSettings(QDialog *popup, QVBoxLayout *box, QWidget *form) {
	const auto top = new QHBoxLayout();
	top->setSpacing(st::gap);
	const auto back = iconButton(u"backToFound"_q, tr("Back to what was found"), u"back"_q);
	setIcon(back, u"back"_q, palette);
	back->setAutoDefault(false);
	back->hide();
	top->addWidget(back);
	const auto field = new QLineEdit();
	field->setObjectName(u"settingsSearch"_q);
	field->setPlaceholderText(tr("Search settings"));
	field->setAccessibleName(tr("Search settings"));
	field->setClearButtonEnabled(true);
	field->setFixedHeight(st::button + 2 * st::line); // With its edge while it has the keyboard, so nothing moves.
	top->addWidget(field, 1);
	box->addLayout(top);
	const auto stack = new QStackedWidget();
	stack->addWidget(form);
	const auto list = new QListWidget();
	list->setObjectName(u"settingsFound"_q);
	list->setFrameShape(QFrame::NoFrame);
	list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
	list->setFocusPolicy(Qt::NoFocus);
	list->setMouseTracking(true);
	list->setAttribute(Qt::WA_Hover);
	list->viewport()->setCursor(Qt::PointingHandCursor);
	list->setItemDelegate(new ResultRow(list, &palette));
	stack->addWidget(list);
	const auto nothing = label(tr("No setting found. Try another word."), u"meta"_q, true);
	nothing->setObjectName(u"noSettings"_q);
	nothing->setAlignment(Qt::AlignHCenter | Qt::AlignTop);
	nothing->setContentsMargins(0, st::margin, 0, 0);
	stack->addWidget(nothing);
	box->addWidget(stack, 1);

	const auto entries = std::make_shared<QList<SettingsEntry>>();
	const auto results = [=] { return entries->isEmpty() ? static_cast<QWidget*>(nothing) : list; };
	const auto show = [=](QWidget *page) {
		stack->setCurrentWidget(page);
		back->setVisible(page == form && !field->text().trimmed().isEmpty());
	};
	// The same results stay as they are, with their place and the chosen one.
	const auto refresh = [=, this] {
		const auto typed = wordsOf(field->text());
		auto found = QList<std::pair<SettingsEntry, Match>>();
		if (!typed.isEmpty()) for (const auto &entry : settingsTable()) {
			if (const auto match = matching(entry, typed)) found.append({ entry, *match });
		}
		std::stable_sort(found.begin(), found.end(), [](const auto &a, const auto &b) {
			return std::pair(!a.second.title, a.second.far) < std::pair(!b.second.title, b.second.far);
		});
		auto next = QList<SettingsEntry>();
		for (const auto &[entry, match] : found) next.append(entry);
		const auto same = next == *entries;
		*entries = next;
		const auto place = list->verticalScrollBar()->value();
		const auto chosen = list->currentRow();
		list->clear();
		for (const auto &[entry, match] : found) {
			const auto item = new QListWidgetItem(entry.title, list);
			item->setData(kPathRole, entry.path);
			item->setData(kIconRole, iconFor(entry));
			auto marks = QVariantList();
			for (const auto &[from, length] : match.found) marks.append(QPoint(from, length));
			item->setData(kFoundRole, marks);
			item->setData(Qt::AccessibleTextRole, entry.path.isEmpty() ? entry.title : tr("%1, in %2").arg(entry.title, entry.path));
		}
		if (!same) return list->scrollToTop();
		list->setCurrentRow(chosen);
		list->doItemsLayout();
		list->verticalScrollBar()->setValue(place);
	};
	sought.refresh = [=] {
		refresh();
		if (stack->currentWidget() != form) show(results());
		field->setFocus(Qt::OtherFocusReason);
	};
	sought.form = [=] { show(form); };
	sought.chats = -1;
	const auto again = [=] {
		if (stack->currentWidget() == form && !field->text().trimmed().isEmpty()) {
			refresh();
			show(results());
		}
		field->setFocus(Qt::OtherFocusReason);
	};
	connect(back, &QPushButton::clicked, popup, again);
	connect(field, &QLineEdit::textChanged, popup, [=, this](const QString &text) {
		if (text.trimmed().isEmpty()) return show(form);
		refresh();
		show(results());
		if (!storage || sought.chats >= 0) return;
		sought.chats = 0;
		countStoredChats([=, this, guard = QPointer<QDialog>(popup)](int count) {
			if (!guard) return;
			sought.chats = count;
			if (stack->currentWidget() == form) return;
			refresh();
			show(results());
		});
	});
	const auto open = [=, this](int row) {
		if (row >= 0 && row < entries->size()) openSetting(entries->at(row));
	};
	connect(list, &QListWidget::itemClicked, popup, [=](QListWidgetItem *item) {
		list->setCurrentItem(item);
		open(list->row(item));
	});
	const auto key = [=](int key, bool again) {
		if (key == Qt::Key_Return || key == Qt::Key_Enter) {
			// Or the button that saves would be pressed.
			if (!again && stack->currentWidget() == list) open(std::max(0, list->currentRow()));
			return true;
		}
		const auto step = key == Qt::Key_Down ? 1 : key == Qt::Key_Up ? -1 : key == Qt::Key_PageDown ? 5 : key == Qt::Key_PageUp ? -5 : 0;
		if (!step || stack->currentWidget() != list) return false;
		const auto now = list->currentRow();
		const auto to = now < 0 ? (step > 0 ? 0 : -1) : now + step < 0 ? (now ? 0 : -1) : std::min(now + step, list->count() - 1);
		list->setCurrentRow(to);
		if (to >= 0) say(field, list->item(to)->data(Qt::AccessibleTextRole).toString());
		return true;
	};
	class Keys final : public QObject {
	public:
		Keys(QObject *parent, std::function<bool(int, bool)> key, std::function<void()> clicked)
		: QObject(parent), _key(std::move(key)), _clicked(std::move(clicked)) {
		}
		bool eventFilter(QObject *, QEvent *event) override {
			if (event->type() == QEvent::MouseButtonPress) _clicked();
			if (event->type() != QEvent::KeyPress) return false;
			const auto pressed = static_cast<QKeyEvent*>(event);
			return _key(pressed->key(), pressed->isAutoRepeat());
		}
	private:
		std::function<bool(int, bool)> _key;
		std::function<void()> _clicked;
	};
	field->installEventFilter(new Keys(field, key, again));
	connect(new QShortcut(QKeySequence::Find, popup), &QShortcut::activated, popup, [=] {
		again();
		field->selectAll();
	});
	// One step back at a time: from the row to the results, from the results to the form, and out.
	connect(new QShortcut(QKeySequence(Qt::Key_Escape), popup), &QShortcut::activated, popup, [=] {
		if (field->text().isEmpty()) popup->reject();
		else if (stack->currentWidget() == form && !field->text().trimmed().isEmpty()) again();
		else field->clear();
	});
	field->setFocus();
}

// Another page takes the place of the settings, which come back with their words as soon as it is closed.
void ChatWindow::State::openSetting(const SettingsEntry &entry) {
	const auto popup = QPointer<QDialog>(dialog);
	if (!popup || popup->objectName() != u"meshDialog"_q || sought.opening || (!currentCall.isEmpty() && !compact)) return;
	if (!online && entry.place != SettingsPlace::Settings && entry.place != SettingsPlace::Background) return;
	// It may have gone meanwhile.
	if (!settingsTable().contains(entry)) return sought.refresh();
	const auto away = [=, this](const std::function<void()> &run) {
		popup->hide();
		sought.home = popup;
		dialog = nullptr;
		run();
		if (!dialog) return settingsAgain();
		connect(dialog, &QObject::destroyed, this, [this] { QTimer::singleShot(0, this, [this] { settingsAgain(); }); });
		markSetting(dialog, entry);
	};
	switch (entry.place) {
	case SettingsPlace::Settings:
		sought.form();
		return markSetting(popup, entry);
	case SettingsPlace::Background:
		popup->findChild<QPushButton*>(u"chatBackground"_q)->click();
		return markSetting(popup->findChild<QDialog*>(u"backgroundDialog"_q), entry);
	case SettingsPlace::Profile:
		popup->hide();
		sought.home = popup;
		dialog = nullptr;
		profile();
		sought.page = true;
		return markSetting(profilePage, entry);
	case SettingsPlace::Alerts: return away([this] { notificationSettings(); });
	case SettingsPlace::Privacy: return away([this] { privacySettings(); });
	case SettingsPlace::Translation:
		sought.opening = true;
		return send(u"translate_state"_q, {}, [=, this](bool ok, QJsonObject now) {
			sought.opening = false;
			if (ok && popup && dialog == popup && popup->isVisible()) away([=, this] { editTranslation(now); });
		});
	case SettingsPlace::Languages: return away([this] { languagesPage(); });
	case SettingsPlace::Files: return away([this] { filesPage(); });
	case SettingsPlace::Devices: return away([this] { devicesPage(); });
	case SettingsPlace::Apps: return away([this] { linkedApps(); });
	case SettingsPlace::Folders: return away([this] { folderPage(); });
	case SettingsPlace::Agent: return away([this] { agent->settings(); });
	case SettingsPlace::Access: return away([this] { agent->access(true); });
	case SettingsPlace::Notices: return away([this] { noticesPage(); });
	}
}

void ChatWindow::State::settingsAgain() {
	const auto home = sought.home;
	if (!home || sought.page) return;
	if (dialog || QApplication::activeModalWidget() || QApplication::activePopupWidget()) {
		// What was found can ask something more once it is closed.
		QTimer::singleShot(200, this, [this] { settingsAgain(); });
		return;
	}
	sought.home = nullptr;
	dialog = home;
	if (!currentCall.isEmpty() && !compact) {
		heldDialog = home;
		return;
	}
	home->show();
	if (w->isActiveWindow()) home->activateWindow();
	if (sought.refresh) sought.refresh();
}

bool ChatWindow::State::backToSettings() {
	if (!sought.home || !sought.page || dialog) return false;
	sought.page = false;
	settingsAgain();
	return true;
}

// The person went on to something else.
void ChatWindow::State::leaveSettings() {
	sought.page = sought.opening = false;
	if (const auto home = std::exchange(sought.home, nullptr)) home->deleteLater();
}
