#include "ChatWindowState.h"
#include "ChatFind.h"
#include "ChatHide.h"
#include "ChatNames.h"
#include "ChatRows.h"
#include "ChatWords.h"
#include "TelegramUi.h"

#include <QtCore/QCollator>
#include <QtCore/QSignalBlocker>
#include <QtGui/QMouseEvent>
#include <QtGui/QPainter>
#include <QtGui/QShortcut>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QStyledItemDelegate>
#include <QtWidgets/QTabBar>

using namespace ChatUi;

#if !defined(Q_OS_MACOS) && !defined(Q_OS_WIN) && !defined(Q_OS_LINUX) // These have their own.
QString ChatUi::spokenName(const QString &name) {
	auto spoken = name.normalized(QString::NormalizationForm_D);
	spoken.removeIf([](QChar c) { return c.category() == QChar::Mark_NonSpacing; });
	return spoken;
}
#endif

namespace {

constexpr auto kRow = 58;
constexpr auto kFace = 46;
constexpr auto kLetters = 44;
// Fewer people, or fewer letters, need no strip at the edge.
constexpr auto kStripPeople = 20;
constexpr auto kStripLetters = 4;
constexpr auto kAgain = 2000;
constexpr auto kAskFaces = 120;
constexpr auto kRequests = 3; // The others are behind “All requests”.

enum Role { Ref = Qt::UserRole, Letter, First, ContactApp, ContactMember, ContactTag };

constexpr auto kFacesAtOnce = 100;

const auto kOther = u"#"_q;

// Where the library answers for the contacts of a linked app instead of a chat.
QString listOf(const QString &app) {
	return u"app:"_q + app + u":contacts"_q;
}

void sortContacts(QList<Contact> &people) {
	auto order = QCollator();
	order.setNumericMode(true);
	order.setCaseSensitivity(Qt::CaseInsensitive);
	for (auto &one : people) {
		one.spoken = spokenName(one.name.trimmed());
		const auto first = one.spoken.isEmpty() ? QChar() : one.spoken.front();
		one.letter = first.isLetter() ? QString(first).toUpper() : kOther;
	}
	std::stable_sort(people.begin(), people.end(), [&](const Contact &a, const Contact &b) {
		if (a.letter != b.letter) {
			if ((a.letter == kOther) != (b.letter == kOther)) return b.letter == kOther;
			return a.letter < b.letter;
		}
		return order.compare(a.spoken, b.spoken) < 0;
	});
}

// The letters at the right edge. The search does the same for those who don’t see them.
class Strip final : public QWidget {
public:
	Strip(QStringList letters, const Colors *colors, std::function<void(QString)> go)
	: _letters(std::move(letters)), _colors(colors), _go(std::move(go)) {
		setFixedWidth(st::inset + st::gap);
		setCursor(Qt::PointingHandCursor);
		ChatHide::plain(this);
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setFont(ChatUi::font(11, true));
		p.setPen(_colors->ink);
		const auto each = step();
		// Where they don’t all fit, some are left out. A click still finds them.
		const auto skip = std::max(1, int(std::ceil(p.fontMetrics().height() / each)));
		for (auto i = 0; i < _letters.size(); i += skip) {
			p.drawText(QRectF(0, top() + i * each, width(), each), Qt::AlignCenter, _letters[i]);
		}
	}
	void mousePressEvent(QMouseEvent *event) override { at(event->position().y()); }
	void mouseMoveEvent(QMouseEvent *event) override { at(event->position().y()); }

private:
	double step() const { return std::min(18., double(height()) / _letters.size()); }
	double top() const { return (height() - step() * _letters.size()) / 2; }
	void at(double y) {
		_go(_letters[std::clamp(int((y - top()) / step()), 0, int(_letters.size()) - 1)]);
	}

	QStringList _letters;
	const Colors *_colors;
	std::function<void(QString)> _go;
};

class PersonRow final : public QStyledItemDelegate {
public:
	PersonRow(QObject *parent, const Colors *colors, std::function<QPixmap(QString)> face)
	: QStyledItemDelegate(parent), _colors(colors), _face(std::move(face)) {}

	QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &) const override { return { kFace, kRow }; }
	void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
		const auto letters = index.data(Letter).toString();
		const auto left = index.data(First).isNull() ? 0 : kLetters;
		const auto row = option.rect.adjusted(left, 0, 0, 0);
		p->save();
		p->setRenderHint(QPainter::Antialiasing);
		if (option.state & (QStyle::State_MouseOver | QStyle::State_HasFocus)) {
			p->setPen(Qt::NoPen);
			p->setBrush(_colors->hover);
			p->drawRoundedRect(row, st::gap, st::gap);
		}
		if (index.data(First).toBool()) {
			p->setFont(ChatUi::font(20, true));
			p->setPen(_colors->muted);
			p->drawText(QRect(option.rect.left(), row.top(), kLetters, row.height()), Qt::AlignCenter, letters);
		}
		const auto place = QPoint(row.left() + st::gap, row.top() + (kRow - kFace) / 2);
		p->drawPixmap(place, _face(index.data(Ref).toString()));
		p->setFont(ChatUi::font(16, true));
		p->setPen(_colors->text);
		const auto words = row.adjusted(st::gap + kFace + st::inset, 0, -st::gap, 0);
		p->drawText(words, Qt::AlignVCenter | Qt::AlignLeft | Qt::TextSingleLine,
			p->fontMetrics().elidedText(index.data(Qt::DisplayRole).toString().simplified(), Qt::ElideRight, words.width()));
		p->restore();
	}

private:
	const Colors *_colors;
	std::function<QPixmap(QString)> _face;
};

}

void ChatWindow::State::buildContacts() {
	book.page = panel();
	book.page->setObjectName(u"contactsPage"_q);
	pages->addWidget(book.page);
	const auto column = new QVBoxLayout(book.page);
	column->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	column->setSpacing(st::gap);
	const auto top = new QHBoxLayout();
	const auto back = iconButton(u"closeContacts"_q, tr("Back"), u"back"_q);
	connect(back, &QPushButton::clicked, this, &State::closeConversation);
	top->addWidget(back);
	top->addWidget(label(tr("Contacts"), u"title"_q));
	top->addStretch();
	column->addLayout(top);
	const auto across = new QHBoxLayout();
	column->addLayout(across, 1);
	const auto middle = new QWidget();
	middle->setMaximumWidth(st::columnWidth);
	across->addStretch(1);
	across->addWidget(middle, 100);
	across->addStretch(1);
	const auto box = new QVBoxLayout(middle);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::gap);
	book.search = new QLineEdit();
	book.search->setObjectName(u"findContact"_q);
	book.search->setPlaceholderText(tr("Search contacts"));
	book.search->setAccessibleName(tr("Search contacts"));
	book.search->setClearButtonEnabled(true);
	book.search->setMinimumHeight(st::button);
	book.search->setMaxLength(120);
	connect(book.search, &QLineEdit::textChanged, this, [this] { renderContacts(); });
	connect(book.search, &QLineEdit::textChanged, this, &State::queueChatTags);
	takesCodes(book.search);
	box->addWidget(book.search);
	book.tabs = new QTabBar();
	book.tabs->setObjectName(u"contactTabs"_q);
	book.tabs->setAccessibleName(tr("SZ Chat and linked apps"));
	book.tabs->setDrawBase(false);
	book.tabs->setExpanding(false);
	book.tabs->setElideMode(Qt::ElideRight);
	book.tabs->setIconSize({ st::title, st::title });
	connect(book.tabs, &QTabBar::currentChanged, this, [this](int index) {
		if (index < 0) return;
		book.places.insert(book.tab, book.list->verticalScrollBar()->value());
		book.tab = book.tabs->tabData(index).toString();
		renderContacts();
		book.list->verticalScrollBar()->setValue(book.places.value(book.tab));
	});
	box->addWidget(book.tabs);
	book.actions = new QWidget();
	const auto actions = new QHBoxLayout(book.actions);
	actions->setContentsMargins(0, 0, 0, 0);
	actions->addWidget(control(u"contactsAdd"_q, tr("Add friends"), [this] { addFriends(); }));
	actions->addWidget(control(u"contactsGroup"_q, tr("New group"), [this] { newGroup(); }));
	actions->addStretch();
	box->addWidget(book.actions);
	book.add = control(u"contactsNew"_q, tr("Add contact"), [this] { newContact(book.tab); });
	book.add->hide();
	box->addWidget(book.add, 0, Qt::AlignLeft);
	book.requests = new QVBoxLayout();
	book.requests->setSpacing(0);
	box->addLayout(book.requests);
	book.note = label({}, u"meta"_q, true);
	book.note->setObjectName(u"contactsNote"_q);
	box->addWidget(book.note);
	const auto below = new QHBoxLayout();
	below->setSpacing(0);
	box->addLayout(below, 1);
	book.list = new QListWidget();
	book.list->setObjectName(u"contactList"_q);
	book.list->setAccessibleName(tr("Contacts"));
	book.list->setUniformItemSizes(true);
	book.list->setMouseTracking(true);
	book.list->setFrameShape(QFrame::NoFrame);
	book.list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
	book.list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	book.list->setItemDelegate(new PersonRow(book.list, &palette, [this](QString ref) { return contactFace(ref); }));
	below->addWidget(book.list, 1);
	book.strip = new QHBoxLayout();
	below->addLayout(book.strip);
	const auto openRow = [this](QListWidgetItem *item) {
		const auto tag = item->data(ContactTag).toString();
		if (!tag.isEmpty()) {
			const auto app = item->data(ContactApp).toString();
			const auto member = item->data(ContactMember).toString();
			return showPerson(member, listOf(app), {}, false, tag);
		}
		openContact(item->data(Ref).toString());
	};
	connect(book.list, &QListWidget::itemClicked, this, openRow);
	connect(book.search, &QLineEdit::returnPressed, this, [this, openRow] {
		if (book.list->count() && !book.search->text().trimmed().isEmpty()) openRow(book.list->item(0));
	});
	const auto enter = new QShortcut(Qt::Key_Return, book.list, nullptr, nullptr, Qt::WidgetShortcut);
	connect(enter, &QShortcut::activated, this, [this, openRow] {
		if (const auto item = book.list->currentItem()) openRow(item);
	});
	book.faces.setSingleShot(true);
	book.faces.setInterval(kAskFaces);
	connect(&book.faces, &QTimer::timeout, this, &State::askFaces);
	connect(book.list->verticalScrollBar(), &QScrollBar::valueChanged, this, [this] { book.faces.start(); });
	book.again.setSingleShot(true);
	connect(&book.again, &QTimer::timeout, this, [this] { loadContacts(); });
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		// Back from somebody’s info.
		if (pages->currentWidget() == book.page) loadContacts();
	});
}

void ChatWindow::State::contacts() {
	if (!online || (!currentCall.isEmpty() && !compact)) return;
	if (pages->currentWidget() != book.page) {
		closeConversation();
		book.tab.clear();
		book.places.clear();
		book.search->clear();
		pages->setCurrentWidget(book.page);
		book.list->scrollToTop();
		reveal(book.page);
	}
	book.search->setFocus(Qt::OtherFocusReason);
}

// Friends are in the list of chats already. The people of linked apps are asked for in parts.
void ChatWindow::State::loadContacts() {
	if (!online || pages->currentWidget() != book.page) return;
	auto friends = QList<Contact>();
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto person = value.toObject();
		const auto ref = str(person, "conversation_id");
		if (ref.isEmpty() || ref == u"you" || ref.contains(u':') || str(person, "kind") == u"group" || flag(person, "blocked")
			|| pending(person) || carrier(ref, false)) continue;
		friends.append({ ref, str(person, "title"), {}, {}, {}, {}, {} });
	}
	sortContacts(friends);
	book.people.insert({}, friends);
	if (book.revision != plugin.revision || book.again.isActive()) {
		if (!book.again.isActive()) {
			book.revision = plugin.revision;
			book.again.start(kAgain);
			for (const auto value : plugin.apps) {
				const auto app = value.toObject();
				if (flag(app, "linked")) loadPeople(str(app, "app_id"), 0, {});
			}
		}
	}
	renderContacts();
}

void ChatWindow::State::loadPeople(const QString &app, int offset, QList<Contact> found) {
	const auto listed = book.listed;
	askQuietly(listed ? u"plugin_contacts"_q : u"plugin_threads"_q, { { u"app_id"_q, app }, { u"offset"_q, offset } }, [=, this](bool ok, QJsonObject part) mutable {
		if (!ok) {
			book.failed.insert(app);
			// Asked again with the next change, or the next time.
			book.revision = -2;
			return renderContacts();
		}
		const auto rows = part[listed ? u"contacts"_q : u"threads"_q].toArray();
		auto had = QSet<QString>();
		for (const auto &one : std::as_const(found)) had.insert(one.ref);
		for (const auto value : rows) {
			const auto row = value.toObject();
			const auto id = str(row, "id");
			auto ref = str(row, listed ? "conversation_id" : "ref");
			if (listed && ref.isEmpty()) ref = listOf(app) + u'/' + id;
			// A chat that moved meanwhile can be in two parts.
			if (flag(row, "group") || had.contains(ref)) continue;
			had.insert(ref);
			found.append({ ref, str(row, listed ? "name" : "title"), app, {}, {}, listed ? id : QString(), str(row, "tag_ref") });
			if (listed && str(book.avatars.value(ref), "kind") != u"image") book.avatars.insert(ref, obj(row, "avatar"));
		}
		if (flag(part, "more") && !rows.isEmpty()) return loadPeople(app, offset + int(rows.size()), found);
		if (listed && std::any_of(found.cbegin(), found.cend(), [](const Contact &one) { return !one.id.startsWith(u"chat:"_q); })) {
			book.whole.insert(app);
		} else {
			book.whole.remove(app);
		}
		sortContacts(found);
		book.failed.remove(app);
		book.people.insert(app, found);
		renderContacts();
	});
}

void ChatWindow::State::renderContacts() {
	if (pages->currentWidget() != book.page) return;
	const auto query = book.search->text().trimmed();
	auto apps = QList<QJsonObject>();
	for (const auto value : plugin.apps) if (flag(value.toObject(), "linked")) apps.append(value.toObject());
	{
		const auto quiet = QSignalBlocker(book.tabs);
		while (book.tabs->count() > apps.size() + 1) book.tabs->removeTab(book.tabs->count() - 1);
		auto current = 0;
		for (auto i = 0; i <= apps.size(); ++i) {
			const auto app = i ? apps[i - 1] : QJsonObject();
			const auto key = str(app, "app_id");
			const auto name = i ? str(app, "name") : tr("SZ Chat");
			const auto known = book.people.contains(key);
			const auto count = book.people.value(key).size();
			if (i == book.tabs->count()) book.tabs->addTab({});
			book.tabs->setTabText(i, QString(name).replace(u'&', u"&&"_q) + (known ? u"  "_q + QString::number(count) : QString()));
			book.tabs->setAccessibleTabName(i, !known ? name : count == 1 ? tr("%1, 1 person").arg(name) : tr("%1, %2 people").arg(name).arg(count));
			book.tabs->setTabData(i, key);
			book.tabs->setTabIcon(i, i ? appIcon(str(app, "source"), name) : QIcon());
			if (key == book.tab) current = i;
		}
		if (!current) book.tab.clear();
		book.tabs->setCurrentIndex(current);
	}
	const auto own = book.tab.isEmpty();
	auto shown = QList<Contact>();
	if (query.isEmpty()) {
		shown = book.people.value(book.tab);
	} else {
		// One’s own friends come first, then the apps in the order of their tabs.
		for (auto i = 0; i < book.tabs->count(); ++i) {
			for (const auto &one : book.people.value(book.tabs->tabData(i).toString())) {
				const auto &target = one.tagRef.isEmpty() ? one.ref : one.tagRef;
				if (ListSearch::matches(one.name, query) || tagMatches(target, query)
						|| (target != one.ref && tagMatches(one.ref, query))) shown.append(one);
			}
		}
	}
	book.tabs->setVisible(query.isEmpty() && !apps.isEmpty());
	book.actions->setVisible(query.isEmpty() && own);
	book.add->setVisible(query.isEmpty() && !own && canReach(book.tab));
	const auto known = book.people.contains(book.tab);
	const auto note = !query.isEmpty() ? (shown.isEmpty() ? tr("No matching people") : QString())
		: !known ? (book.failed.contains(book.tab) ? tr("Couldn’t load these contacts.") : tr("Loading…"))
		: shown.isEmpty() ? tr("No contacts yet") : own || book.whole.contains(book.tab) ? QString() : tr("People you have a chat with");
	book.note->setText(note);
	book.note->setVisible(!note.isEmpty());
	const auto asking = renderRequests(query);
	if (asking && shown.isEmpty()) book.note->hide();
	auto now = QStringList{ query.isEmpty() ? book.tab : u"?"_q };
	for (const auto &one : shown) now << one.ref << one.name << one.tagRef << one.app << one.id;
	if (now == book.drawn) {
		book.list->viewport()->update();
		return book.faces.start();
	}
	const auto same = !book.drawn.isEmpty() && book.drawn.front() == now.front();
	const auto place = same ? book.list->verticalScrollBar()->value() : 0;
	const auto before = book.list->currentItem() ? book.list->currentItem()->data(Ref).toString() : QString();
	book.drawn = now;
	book.list->clear();
	auto letters = QStringList();
	for (const auto &one : shown) {
		const auto item = new QListWidgetItem(one.name, book.list);
		item->setData(Ref, one.ref);
		if (!one.tagRef.isEmpty() && !one.app.isEmpty() && !one.id.isEmpty()) {
			item->setData(ContactApp, one.app);
			item->setData(ContactMember, one.id);
			item->setData(ContactTag, one.tagRef);
		}
		if (query.isEmpty()) {
			const auto first = letters.isEmpty() || letters.back() != one.letter;
			if (first) letters.append(one.letter);
			item->setData(Letter, one.letter);
			item->setData(First, first);
		}
		if (one.ref == before) book.list->setCurrentItem(item);
	}
	book.list->doItemsLayout();
	book.list->verticalScrollBar()->setValue(place);
	clear(book.strip);
	if (shown.size() >= kStripPeople && letters.size() >= kStripLetters) {
		book.strip->addWidget(new Strip(letters, &palette, [this](const QString &letter) {
			for (auto i = 0; i < book.list->count(); ++i) {
				const auto item = book.list->item(i);
				if (item->data(Letter).toString() == letter) return book.list->scrollToItem(item, QAbstractItemView::PositionAtTop);
			}
		}));
		showAll(book.strip);
	}
	book.faces.start();
}

// Who wants to be a friend comes first, in the tab of their app. A click does what it does in the chat list.
bool ChatWindow::State::renderRequests(const QString &query) {
	clear(book.requests);
	auto asking = QList<QJsonObject>();
	for (const auto value : inbox[u"rows"].toArray()) {
		const auto person = value.toObject();
		const auto app = str(obj(person, "app"), "id");
		// Whom one asked oneself stands here only for a linked app: friends have their own page for it.
		if (app.isEmpty() ? !incoming(person) : !pending(person)) continue;
		if (linkedRef(str(person, "conversation_id")) || (query.isEmpty() && app != book.tab)) continue;
		if (ListSearch::matches(str(person, "title"), query)) asking.append(person);
	}
	if (asking.isEmpty()) return false;
	const auto title = label(tr("Friend requests"), u"section"_q);
	title->setContentsMargins(st::rowLeft, st::gap, 0, st::unit);
	book.requests->addWidget(title);
	for (const auto &person : asking.mid(0, kRequests)) {
		const auto key = str(person, "conversation_id");
		const auto tile = rowButton({ u"ask-"_q + key, str(person, "title"), ChatWords::preview(str(person, "subtitle")), str(person, "time_label"),
			obj(person, "avatar") }, palette);
		connect(tile, &QAbstractButton::clicked, this, [=, this] {
			const auto live = contact(key);
			if (!live.isEmpty()) open(key, false, live);
		});
		book.requests->addWidget(tile);
	}
	if (asking.size() > kRequests) {
		book.requests->addWidget(control(u"allRequests"_q, tr("All %1 requests").arg(asking.size()), [this] { addFriends(); }), 0, Qt::AlignLeft);
	}
	showAll(book.requests);
	return true;
}

// The picture of a person as the chat list has it, or as their profile told.
QPixmap ChatWindow::State::contactFace(const QString &ref) {
	auto data = obj(contact(ref), "avatar");
	if (data.isEmpty() || str(data, "kind") != u"image") {
		const auto later = book.avatars.value(ref);
		if (!later.isEmpty()) data = later;
	}
	const auto searching = !book.search->text().trimmed().isEmpty();
	const auto theme = palette.surface.name();
	auto &kept = book.pictures[ref + (searching ? u"?"_q : QString()) + theme];
	if (!kept.second.isNull() && kept.first == data) return kept.second;
	auto name = QString(), app = QString();
	for (const auto &people : std::as_const(book.people)) {
		for (const auto &one : people) if (one.ref == ref) name = one.name, app = one.app;
	}
	Avatar face(data, name, kFace);
	if (searching && !app.isEmpty()) {
		const auto from = linkedApp(app);
		face.setApp(str(from, "source"), str(from, "name"));
	}
	const auto ratio = book.list->devicePixelRatioF();
	auto drawn = QPixmap(QSize(kFace, kFace) * ratio);
	drawn.setDevicePixelRatio(ratio);
	drawn.fill(Qt::transparent);
	face.ensurePolished();
	face.render(&drawn, {}, {}, QWidget::DrawChildren);
	kept = { data, drawn };
	return drawn;
}

// Older chats of a linked app aren’t in the list. Only for those on screen their profile is asked.
void ChatWindow::State::askFaces() {
	if (!online || pages->currentWidget() != book.page) return;
	const auto view = book.list->viewport()->rect();
	if (book.listed) {
		auto seen = QSet<QString>();
		for (auto item = book.list->itemAt(1, 1); item && book.list->visualItemRect(item).intersects(view);
			item = book.list->item(book.list->row(item) + 1)) seen.insert(item->data(Ref).toString());
		for (auto it = book.people.cbegin(); it != book.people.cend(); ++it) {
			if (it.key().isEmpty()) continue;
			auto ids = QJsonArray();
			auto refs = QHash<QString, QString>();
			for (const auto &one : it.value()) {
				if (ids.size() == kFacesAtOnce) break;
				if (!seen.contains(one.ref) || book.asked.value(one.ref, -2) == plugin.revision
					|| str(book.avatars.value(one.ref), "kind") == u"image") continue;
				book.asked.insert(one.ref, plugin.revision);
				refs.insert(one.id, one.ref);
				ids.append(one.id);
			}
			if (ids.isEmpty()) continue;
			askQuietly(u"plugin_contacts"_q, { { u"app_id"_q, it.key() }, { u"ids"_q, ids } }, [=, this](bool ok, QJsonObject part) {
				if (!ok) return;
				for (const auto value : part[u"contacts"].toArray()) {
					const auto row = value.toObject();
					const auto ref = refs.value(str(row, "id"));
					if (!ref.isEmpty()) book.avatars.insert(ref, obj(row, "avatar"));
				}
				book.list->viewport()->update();
			});
		}
		return;
	}
	for (auto item = book.list->itemAt(1, 1); item; item = book.list->item(book.list->row(item) + 1)) {
		if (!book.list->visualItemRect(item).intersects(view)) return;
		const auto ref = item->data(Ref).toString();
		if (!linkedRef(ref) || !contact(ref).isEmpty() || book.asked.value(ref, -2) == plugin.revision
			|| str(book.avatars.value(ref), "kind") == u"image") continue;
		book.asked.insert(ref, plugin.revision);
		askQuietly(u"person"_q, { { u"conversation_id"_q, ref } }, [=, this](bool ok, QJsonObject person) {
			if (!ok) return;
			book.avatars.insert(ref, obj(person, "avatar"));
			book.list->viewport()->update();
		});
	}
}

// Somebody without a chat has a profile too, where one can be started.
void ChatWindow::State::openContact(const QString &ref) {
	for (auto it = book.people.cbegin(); it != book.people.cend(); ++it) {
		const auto list = listOf(it.key());
		if (it.key().isEmpty() || !ref.startsWith(list + u'/')) continue;
		return showPerson(ref.mid(list.size() + 1), list);
	}
	openInfo(ref);
}

// Another profile, or none: nothing of the last one stays.
void ChatWindow::State::forgetContacts() {
	book.again.stop();
	book.faces.stop();
	book.people.clear();
	book.failed.clear();
	book.whole.clear();
	book.avatars.clear();
	book.asked.clear();
	book.pictures.clear();
	book.drawn.clear();
	book.places.clear();
	book.tab.clear();
	book.revision = -2;
	if (book.list) book.list->clear();
}
