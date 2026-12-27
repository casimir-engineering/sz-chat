#include "ChatWindowState.h"

#include <QtCore/QLocale>
#include <QtCore/QSignalBlocker>
#include <QtCore/QUuid>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QDialog>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QRadioButton>

#include <algorithm>
#include <memory>

// Adding a contact in a linked app: one search for each press of Search, one request for each press of the button under
// the person who was found. Only this page may do either. What is typed here goes to the library and nowhere else.
using namespace ChatUi;

namespace {

constexpr auto kFace = 96;
constexpr auto kLongest = 64;

// The regions of ISO 3166 and what is dialed for them. Where several share a number, the first one stands for it.
constexpr auto kLands =
	"US1 CA1 AG1 AI1 AS1 BB1 BM1 BS1 DM1 DO1 GD1 GU1 JM1 KN1 KY1 LC1 MP1 MS1 PR1 SX1 TC1 TT1 VC1 VG1 VI1 RU7 KZ7 EG20 ZA27 GR30 NL31 "
	"BE32 FR33 ES34 HU36 IT39 VA39 RO40 CH41 AT43 GB44 GG44 IM44 JE44 DK45 SE46 NO47 SJ47 PL48 DE49 PE51 MX52 CU53 AR54 BR55 CL56 "
	"CO57 VE58 MY60 AU61 CC61 CX61 ID62 PH63 NZ64 SG65 TH66 JP81 KR82 VN84 CN86 TR90 IN91 PK92 AF93 LK94 MM95 IR98 SS211 MA212 "
	"EH212 DZ213 TN216 LY218 GM220 SN221 MR222 ML223 GN224 CI225 BF226 NE227 TG228 BJ229 MU230 LR231 SL232 GH233 NG234 TD235 CF236 "
	"CM237 CV238 ST239 GQ240 GA241 CG242 CD243 AO244 GW245 IO246 SC248 SD249 RW250 ET251 SO252 DJ253 KE254 TZ255 UG256 BI257 MZ258 "
	"ZM260 MG261 RE262 YT262 ZW263 NA264 MW265 LS266 BW267 SZ268 KM269 SH290 ER291 AW297 FO298 GL299 GI350 PT351 LU352 IE353 IS354 "
	"AL355 MT356 CY357 FI358 AX358 BG359 LT370 LV371 EE372 MD373 AM374 BY375 AD376 MC377 SM378 UA380 RS381 ME382 XK383 HR385 SI386 "
	"BA387 MK389 CZ420 SK421 LI423 FK500 BZ501 GT502 SV503 HN504 NI505 CR506 PA507 PM508 HT509 GP590 BL590 MF590 BO591 GY592 EC593 "
	"GF594 PY595 MQ596 SR597 UY598 CW599 BQ599 TL670 NF672 BN673 NR674 PG675 TO676 SB677 VU678 FJ679 PW680 WF681 CK682 NU683 WS685 "
	"KI686 NC687 TV688 PF689 TK690 FM691 MH692 KP850 HK852 MO853 KH855 LA856 BD880 TW886 MV960 LB961 JO962 SY963 IQ964 KW965 SA966 "
	"YE967 OM968 PS970 AE971 IL972 BH973 QA974 BT975 MN976 NP977 TJ992 TM993 AZ994 GE995 KG996 UZ998";

struct Land {
	QString region, name, number;
};

const QList<Land> &lands() {
	static const auto all = [] {
		auto result = QList<Land>();
		for (const auto &one : QString::fromLatin1(kLands).split(u' ')) {
			const auto region = one.left(2);
			result.append({ region, QLocale::territoryToString(QLocale::codeToTerritory(region)), one.mid(2) });
		}
		return result;
	}();
	return all;
}

// By name in the list. A letter typed there goes to the next one that begins with it.
QComboBox *landChoice() {
	const auto result = new LongCombo();
	auto sorted = lands();
	std::ranges::sort(sorted, [](const Land &a, const Land &b) { return QString::localeAwareCompare(a.name, b.name) < 0; });
	for (const auto &one : std::as_const(sorted)) result->addItem(u"%1 +%2"_q.arg(one.name, one.number), one.region);
	const auto here = result->findData(QLocale::territoryToCode(QLocale::system().territory()));
	result->setCurrentIndex(std::max(here, 0));
	result->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
	result->setMinimumContentsLength(12);
	return result;
}

QString numberOf(const QString &region) {
	for (const auto &one : lands()) if (one.region == region) return one.number;
	return {};
}

// Numbers copied from an address book often have signs around them that nobody sees. They only say in which direction the
// text runs, and the library takes no text with them.
QString signless(QString text) {
	text.removeIf([](QChar one) {
		const auto code = one.unicode();
		return code == 0x200e || code == 0x200f || (code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x2069);
	});
	return text;
}

// “+86 138…” names its country itself. True once that much of it is there.
bool takeLand(QComboBox *choice, QLineEdit *field) {
	const auto text = signless(field->text()).trimmed();
	if (!text.startsWith(u'+') && !text.startsWith(QChar(0xFF0B))) return false;
	auto digits = QString();
	auto at = 1;
	for (; at < text.size() && digits.size() < 3; ++at) {
		if (text[at].isDigit()) digits.append(QChar(u'0' + text[at].digitValue()));
		else if (text[at].isLetter()) return false;
		if (digits.isEmpty()) continue;
		const auto now = numberOf(choice->currentData().toString()) == digits;
		const auto found = std::ranges::find(lands(), digits, &Land::number);
		if (!now && found == lands().end()) continue;
		if (!now) choice->setCurrentIndex(choice->findData(found->region));
		field->setText(text.mid(at + 1).trimmed());
		return true;
	}
	return false;
}

// Counted in characters, as the library does it, not in what Qt keeps them in.
void limit(QLineEdit *field, const std::shared_ptr<int> &most) {
	QObject::connect(field, &QLineEdit::textChanged, field, [=](const QString &text) {
		const auto points = text.toUcs4();
		if (points.size() <= *most) return;
		const auto at = field->cursorPosition();
		field->setText(QString::fromUcs4(reinterpret_cast<const char32_t*>(points.constData()), *most));
		field->setCursorPosition(at);
	});
}

}

bool ChatWindow::State::canReach(const QString &app) const {
	return reach.supported && online && !obj(linkedApp(app), "add_contact").isEmpty();
}

void ChatWindow::State::newContact(const QString &app) {
	if (dialog || !canReach(app)) return;
	const auto from = linkedApp(app);
	const auto name = str(from, "name");
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"newContact"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setWindowTitle(tr("Add contact"));
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto top = new QHBoxLayout();
	const auto icon = new QLabel();
	icon->setPixmap(appIcon(str(from, "source"), name).pixmap(st::title, st::title));
	icon->setProperty("plain", true);
	top->addWidget(icon);
	top->addWidget(label(tr("Add a contact in %1").arg(name), u"title"_q, true), 1);
	box->addLayout(top);

	struct Page {
		QList<QRadioButton*> kinds;
		QStringList ways;
		QJsonObject data;
		QString drawn; // The person whose card stands there.
		QString pressed; // The one the button was pressed for: no second request.
		std::shared_ptr<int> greeting = std::make_shared<int>(200), remark = std::make_shared<int>(kLongest);
		bool asking = false;
	};
	const auto page = std::make_shared<Page>();
	const auto kinds = new QHBoxLayout();
	kinds->setSpacing(st::inset);
	const auto by = obj(from, "add_contact")[u"by"].toArray();
	auto only = QString();
	for (const auto value : by) {
		const auto one = value.toObject();
		const auto way = str(one, "by");
		if (way != u"username" && way != u"phone") continue;
		only = legible(str(one, "label"));
		page->ways.append(way);
		const auto kind = new QRadioButton(QString(only).replace(u'&', u"&&"_q));
		kind->setObjectName(u"reachBy-"_q + way);
		kind->setAutoExclusive(true);
		page->kinds.append(kind);
		kinds->addWidget(kind);
	}
	kinds->addStretch();
	if (page->ways.isEmpty()) {
		popup->deleteLater();
		dialog = nullptr;
		return;
	}
	page->kinds.front()->setChecked(true);
	box->addLayout(kinds);
	if (page->ways.size() == 1) {
		page->kinds.front()->hide();
		box->addWidget(label(only, u"meta"_q, true));
	}
	const auto entry = new QHBoxLayout();
	entry->setSpacing(st::gap);
	const auto land = landChoice();
	land->setObjectName(u"reachLand"_q);
	land->setAccessibleName(tr("Country"));
	entry->addWidget(land);
	const auto field = new QLineEdit();
	field->setObjectName(u"reachValue"_q);
	field->setMaxLength(kLongest);
	field->setInputMethodHints(Qt::ImhNoPredictiveText | Qt::ImhNoAutoUppercase | Qt::ImhSensitiveData);
	entry->addWidget(field, 1);
	const auto look = button(tr("Search"), u"reachSearch"_q, u"primary"_q);
	look->setAutoDefault(false);
	entry->addWidget(look);
	box->addLayout(entry);
	const auto note = label({}, u"warning"_q, true);
	note->setObjectName(u"reachNote"_q);
	note->hide();
	box->addWidget(note);

	const auto card = panel(u"card"_q);
	card->hide();
	const auto inside = new QVBoxLayout(card);
	inside->setContentsMargins(st::inset, st::inset, st::inset, st::inset);
	inside->setSpacing(st::gap);
	const auto face = new Avatar({}, {}, kFace);
	face->setObjectName(u"reachPicture"_q);
	inside->addWidget(face, 0, Qt::AlignCenter);
	const auto middle = [&](const QString &kind, const QString &called) {
		const auto result = ChatHide::personal(label({}, kind, true));
		result->setObjectName(called);
		result->setAlignment(Qt::AlignCenter);
		inside->addWidget(result);
		return result;
	};
	const auto who = middle(u"title"_q, u"reachName"_q);
	const auto line = middle(u"meta"_q, u"reachLine"_q);
	const auto title = middle(u"name"_q, u"reachTitle"_q);
	const auto text = middle({}, u"reachText"_q);
	// What goes along with a request, where the app has a place for it.
	struct Extra {
		QWidget *holder;
		QLabel *title;
		QLineEdit *field;
		QLabel *note;
	};
	const auto extra = [&](const QString &called, const std::shared_ptr<int> &most) {
		const auto holder = new QWidget();
		const auto rows = new QVBoxLayout(holder);
		rows->setContentsMargins(0, 0, 0, 0);
		rows->setSpacing(st::unit);
		const auto heading = ChatHide::personal(label({}, u"meta"_q, true));
		const auto input = new QLineEdit();
		const auto below = ChatHide::personal(label({}, u"meta"_q, true));
		input->setObjectName(called);
		limit(input, most);
		rows->addWidget(heading);
		rows->addWidget(input);
		rows->addWidget(below);
		holder->hide();
		inside->addWidget(holder);
		return Extra{ holder, heading, input, below };
	};
	const auto hello = extra(u"reachGreeting"_q, page->greeting);
	const auto own = extra(u"reachRemark"_q, page->remark);
	const auto answers = new QHBoxLayout();
	inside->addLayout(answers);
	box->addWidget(card);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	const auto close = control(u"closeReach"_q, tr("Close"), [popup] { popup->reject(); });
	close->setAutoDefault(false);
	foot->addWidget(close);
	box->addLayout(foot);

	const auto fit = [=] {
		// From the inside out, or the page still counts with the texts before.
		for (const auto part : { hello.holder, own.holder, card }) part->layout()->activate();
		popup->setFixedHeight(popup->layout()->totalHeightForWidth(popup->width()));
	};
	const auto draw = std::make_shared<std::function<void()>>();
	const auto way = [=] {
		for (auto i = 0; i != page->kinds.size(); ++i) if (page->kinds[i]->isChecked()) return page->ways[i];
		return page->ways.front();
	};
	const auto say = [=](const QString &words) {
		note->setText(words);
		note->setVisible(!words.isEmpty());
		fit();
	};
	const auto ready = [=, this] {
		const auto state = str(page->data, "state");
		look->setEnabled(online && !page->asking && state != u"searching" && state != u"sending" && !field->text().trimmed().isEmpty());
	};
	const auto turn = [=] {
		const auto phone = way() == u"phone";
		land->setVisible(phone);
		for (const auto one : page->kinds) if (one->isChecked()) field->setAccessibleName(QString(one->text()).replace(u"&&"_q, u"&"_q));
		if (phone) takeLand(land, field);
		say({});
	};
	for (const auto one : std::as_const(page->kinds)) {
		connect(one, &QRadioButton::toggled, popup, [=](bool on) {
			if (!on) return;
			// A name isn’t a number, nor the other way round.
			field->clear();
			const auto state = str(page->data, "state");
			if (state != u"searching" && state != u"sending") {
				page->data = {};
				(*draw)();
			}
			turn();
			field->setFocus(Qt::OtherFocusReason);
		});
	}
	connect(field, &QLineEdit::textEdited, popup, [=] { if (way() == u"phone") takeLand(land, field); });
	connect(field, &QLineEdit::textChanged, popup, [=] {
		if (!note->isHidden()) say({});
		ready();
	});
	connect(look, &QPushButton::clicked, popup, [=, this, guard = QPointer<QDialog>(popup)] {
		ready();
		if (!look->isEnabled()) return;
		const auto phone = way() == u"phone";
		const auto wrong = phone ? tr("Check the number and the country.") : tr("Check the spelling.");
		const auto value = signless(field->text()).trimmed();
		// A number with a country nobody has.
		if (phone && (value.startsWith(u'+') || value.startsWith(QChar(0xFF0B)))) return say(wrong);
		auto fields = QJsonObject{ { u"app_id"_q, app }, { u"by"_q, way() }, { u"value"_q, value } };
		if (phone) fields.insert(u"country"_q, numberOf(land->currentData().toString()));
		page->asking = true;
		say({});
		ready();
		askQuietly(u"find_contact"_q, fields, [=](bool ok, QJsonObject error) {
			if (!guard) return;
			page->asking = false;
			// Whoever this search finds may be asked, also if it is the same person again.
			if (ok) page->pressed.clear();
			ready();
			if (ok || str(error, "code") == u"busy") return;
			say(str(error, "code") == u"invalid_field" ? wrong : tr("Couldn’t search. Try again."));
		});
	});
	connect(field, &QLineEdit::returnPressed, look, &QPushButton::click);

	const auto leave = [=, this](std::function<void()> next) {
		popup->close();
		QTimer::singleShot(0, this, next); // The window is gone only after this event.
	};
	const auto act = [=, this](const QString &command) {
		const auto person = obj(page->data, "person");
		const auto found = str(person, "found_id");
		if (command == u"message") {
			const auto there = obj(page->data, "message");
			return leave([=, this] { showPerson(str(there, "member_id"), str(there, "conversation_id"), {}, true); });
		} else if (command == u"show_needs_you") {
			return leave([=, this] {
				if (linkedApp(app).isEmpty()) return;
				search->clear();
				chooseFolder(u"app:"_q + app);
			});
		} else if (command != u"add_contact" || found.isEmpty() || page->pressed == found || !online) {
			return;
		}
		// Made here, once for this press. The button is gone before anything is sent.
		page->pressed = found;
		auto fields = QJsonObject{ { u"app_id"_q, app }, { u"found_id"_q, found }, { u"request_id"_q, QUuid::createUuid().toString(QUuid::Id128) } };
		const auto words = signless(hello.field->text()).simplified(), remark = signless(own.field->text()).simplified(); // A pasted line break too.
		if (!hello.holder->isHidden() && !words.isEmpty()) fields.insert(u"greeting"_q, words);
		if (!own.holder->isHidden() && !remark.isEmpty()) fields.insert(u"remark"_q, remark);
		(*draw)();
		askQuietly(u"add_contact"_q, fields, [=, guard = QPointer<QDialog>(popup)](bool ok, QJsonObject) {
			if (guard && !ok) say(tr("Nothing was sent. Search again."));
		});
	};
	*draw = [=, this] {
		const auto &data = page->data;
		const auto person = obj(data, "person");
		const auto found = str(person, "found_id");
		if (!person.isEmpty() && found != page->drawn) {
			page->drawn = found;
			hello.field->clear();
			own.field->clear();
		}
		const auto called = str(person, "name");
		const auto put = [](QLabel *view, const QString &words) {
			view->setText(legible(words));
			view->setVisible(!words.isEmpty());
		};
		face->setPerson(obj(person, "avatar"), called);
		face->setVisible(!person.isEmpty());
		put(who, called);
		put(line, str(person, "line"));
		put(title, str(data, "title"));
		put(text, str(data, "text"));
		clear(answers);
		answers->addStretch();
		auto adds = false;
		const auto actions = data[u"actions"].toArray();
		for (const auto value : actions) {
			const auto command = str(value.toObject(), "action");
			const auto add = command == u"add_contact";
			if ((add && (found.isEmpty() || page->pressed == found)) || (!add && command != u"message" && command != u"show_needs_you")) continue;
			adds |= add;
			const auto one = control(u"reach-"_q + command, str(value.toObject(), "label"), [=] { act(command); }, true);
			one->setAutoDefault(false); // Return alone must not send a request.
			answers->addWidget(one);
		}
		answers->addStretch();
		const auto greeting = obj(data, "greeting"), remark = obj(data, "remark");
		*page->greeting = std::max(greeting[u"max"].toInt(), 1);
		*page->remark = std::max(remark[u"max"].toInt(), 1);
		hello.holder->setVisible(adds && !greeting.isEmpty());
		own.holder->setVisible(adds && !remark.isEmpty());
		hello.title->setText(tr("Message to %1 (optional)").arg(legible(called)));
		own.title->setText(tr("Your own name for %1 (optional)").arg(legible(called)));
		hello.field->setAccessibleName(hello.title->text());
		own.field->setAccessibleName(own.title->text());
		put(hello.note, str(greeting, "text"));
		put(own.note, tr("Only you see it."));
		showAll(answers);
		card->setVisible(!person.isEmpty() || !title->text().isEmpty() || !text->text().isEmpty());
		ready();
		fit();
	};
	const auto subscribe = [=, this] {
		stop(reach.token);
		reach.token = host->subscribe(u"add_contact"_q, { { u"app_id"_q, app } });
	};
	reach.app = app;
	reach.page = [=](const QJsonObject &data) {
		if (data == page->data) return;
		page->data = data;
		(*draw)();
	};
	// The line to the library was gone: what it had found is gone too, what was typed stays.
	reach.again = [=, this] {
		page->asking = false;
		page->data = {};
		(*draw)();
		if (online) subscribe();
	};
	connect(popup, &QDialog::finished, this, [=, this] {
		stop(reach.token);
		reach.page = nullptr;
		reach.again = nullptr;
		reach.app.clear();
		*draw = nullptr; // It holds itself through the buttons.
	});
	subscribe();
	turn();
	(*draw)();
	popup->show();
	field->setFocus(Qt::OtherFocusReason);
}
