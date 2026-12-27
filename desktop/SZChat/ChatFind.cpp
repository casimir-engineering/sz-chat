#include "ChatFind.h"
#include "ChatSpokenNames.h"
#include "ChatStyle.h"

#include <QtCore/QPointer>
#include <QtCore/QTimer>
#include <QtGui/QKeyEvent>
#include <QtGui/QScreen>
#include <QtWidgets/QFrame>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QVBoxLayout>

namespace ChatUi {

namespace {

constexpr auto kCaption = Qt::UserRole + 100;
constexpr auto kAlways = Qt::UserRole + 101;
constexpr auto kWords = Qt::UserRole + 102;

QString folded(const QString &text) {
	auto result = QString();
	for (const auto c : text.normalized(QString::NormalizationForm_KD)) {
		if (!c.isMark()) result.append(c);
	}
	return result.toCaseFolded().simplified();
}

}

ListSearch::ListSearch(QWidget *list, Filter filter) : _list(list), _filter(std::move(filter)) {
	setObjectName(u"listSearch"_q);
	setPlaceholderText(tr("Search"));
	setAccessibleName(tr("Search"));
	setClearButtonEnabled(true);
	const auto nothing = label(tr("Nothing found"), u"meta"_q);
	nothing->setAlignment(Qt::AlignCenter);
	nothing->setAttribute(Qt::WA_TransparentForMouseEvents);
	nothing->setParent(list);
	nothing->hide();
	_nothing = nothing;
	list->installEventFilter(this);
	connect(this, &QLineEdit::textChanged, this, [this] { refresh(); });
	refresh();
}

ListSearch *ListSearch::above(QListWidget *list, QVBoxLayout *box, const QString &placeholder) {
	const auto result = new ListSearch(list, [=](const QString &query) {
		auto count = Count();
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			if (item->data(kAlways).toBool()) continue;
			const auto caption = item->data(kCaption).toBool();
			const auto shown = caption ? query.isEmpty() : matches(item->text() + u' ' + item->data(kWords).toString(), query);
			item->setHidden(!shown);
			// A message must not go to a chat that can’t be seen. Ticks stay.
			if (!shown && item->isSelected()) item->setSelected(false);
			if (caption) continue;
			++count.all;
			count.shown += shown ? 1 : 0;
		}
		return count;
	});
	if (!placeholder.isEmpty()) {
		result->setPlaceholderText(placeholder);
		result->setAccessibleName(placeholder);
	}
	box->insertWidget(box->indexOf(list), result);
	result->refresh();
	const auto later = [result] {
		if (std::exchange(result->_waiting, true)) return;
		QTimer::singleShot(0, result, [result] {
			result->_waiting = false;
			result->refresh();
		});
	};
	connect(list->model(), &QAbstractItemModel::rowsInserted, result, later);
	connect(list->model(), &QAbstractItemModel::rowsRemoved, result, later);
	return result;
}

bool ListSearch::matches(const QString &text, const QString &query) {
	const auto inside = folded(text);
	const auto words = folded(query).split(u' ', Qt::SkipEmptyParts);
	return std::all_of(words.cbegin(), words.cend(), [&](const QString &word) { return inside.contains(word) || SpokenNames::find(word, inside); });
}

void ListSearch::expect(int count) {
	_expected = count;
	refresh();
}

void ListSearch::refresh() {
	const auto query = text().trimmed();
	const auto count = _filter(query);
	// Shown before it is in its window it would be one of its own for a moment, and closing that closes every open menu.
	setVisible(parentWidget() && (std::max(count.all, _expected) > kShort || !text().isEmpty()));
	_nothing->setVisible(!query.isEmpty() && !count.shown);
	place();
	if (!query.isEmpty() && loadMore) loadMore();
}

void ListSearch::place() {
	_nothing->setGeometry(_list->rect());
	_nothing->raise();
}

bool ListSearch::eventFilter(QObject *object, QEvent *event) {
	if (object == _list && event->type() == QEvent::Resize) place();
	return QLineEdit::eventFilter(object, event);
}

void ListSearch::keyPressEvent(QKeyEvent *event) {
	const auto list = qobject_cast<QListWidget*>(_list);
	if (list && event->key() == Qt::Key_Down) {
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			if (item->isHidden() || item->data(kCaption).toBool()) continue;
			list->setCurrentItem(item);
			list->setFocus();
			return;
		}
	}
	QLineEdit::keyPressEvent(event);
	// The window’s main button must not take it.
	if (event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter) event->accept();
}

QListWidgetItem *listCaption(QListWidget *list, const QString &text) {
	const auto result = new QListWidgetItem(text, list);
	result->setFlags(Qt::ItemIsEnabled);
	result->setData(kCaption, true);
	return result;
}

void setSearchWords(QListWidgetItem *item, const QString &words) {
	item->setData(kWords, words);
}

QWidget *pickFrom(QWidget *parent, QPoint place, int width, const QList<Choice> &choices, std::function<void(QString)> done, const QString &title) {
	const auto popup = ChatHide::plain(new QFrame(parent, Qt::Popup));
	popup->setObjectName(u"longMenu"_q);
	popup->setProperty("panel", true);
	popup->setAttribute(Qt::WA_StyledBackground);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::gap, st::gap, st::gap, st::gap);
	box->setSpacing(st::gap);
	if (!title.isEmpty()) box->addWidget(label(title, u"meta"_q, true));
	const auto list = new QListWidget();
	list->setObjectName(u"longMenuList"_q);
	list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	auto current = static_cast<QListWidgetItem*>(nullptr);
	for (const auto &choice : choices) {
		const auto item = new QListWidgetItem(choice.text, list);
		item->setData(Qt::UserRole, choice.id);
		item->setData(kAlways, choice.always);
		item->setFlags(Qt::ItemIsEnabled | Qt::ItemIsSelectable);
		if (choice.checkable) item->setCheckState(choice.checked ? Qt::Checked : Qt::Unchecked);
		if (choice.checked && !current) current = item;
	}
	box->addWidget(list);
	const auto search = ListSearch::above(list, box);
	const auto row = std::max(1, list->sizeHintForRow(0));
	list->setFixedHeight(row * std::min(int(choices.size()), 10) + st::unit);
	const auto take = [=](QListWidgetItem *item) {
		if (!popup->isVisible()) return;
		const auto id = item->data(Qt::UserRole).toString();
		popup->close();
		done(id);
	};
	QObject::connect(list, &QListWidget::itemClicked, popup, take);
	QObject::connect(list, &QListWidget::itemActivated, popup, take);
	// Return takes the first match.
	QObject::connect(search, &QLineEdit::returnPressed, popup, [=] {
		if (search->text().trimmed().isEmpty()) return;
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			if (!item->isHidden() && !item->data(kAlways).toBool()) return take(item);
		}
	});
	popup->setFixedWidth(std::max(width, int(st::sideMin)));
	popup->adjustSize();
	if (const auto screen = parent->screen()) {
		const auto area = screen->availableGeometry();
		place.setX(std::clamp(place.x(), area.left(), std::max(area.left(), area.right() - popup->width())));
		place.setY(std::clamp(place.y(), area.top(), std::max(area.top(), area.bottom() - popup->height())));
	}
	popup->move(place);
	popup->show();
	if (current) {
		list->setCurrentItem(current);
		list->scrollToItem(current, QAbstractItemView::PositionAtCenter);
	}
	search->setFocus();
	return popup;
}

void LongCombo::showPopup() {
	if (count() <= ListSearch::kShort) return QComboBox::showPopup();
	auto choices = QList<Choice>();
	for (auto i = 0; i < count(); ++i) {
		choices.append({ QString::number(i), itemText(i), true, i == currentIndex() });
	}
	// Below the window: a list that belongs to the field itself gets no background from the style.
	pickFrom(window(), mapToGlobal(QPoint(0, height())), width(), choices, [this, guard = QPointer<QWidget>(this)](QString id) {
		if (!guard) return;
		setCurrentIndex(id.toInt());
		if (guard) Q_EMIT activated(id.toInt());
	});
}

}
