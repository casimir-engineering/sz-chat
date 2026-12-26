#include "ChatImageScan.h"
#include "ChatPictures.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QDir>
#include <QtGui/QClipboard>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtSvg/QSvgRenderer>
#include <QtWidgets/QApplication>
#include <QtWidgets/QGridLayout>
#include <QtWidgets/QScrollArea>

using namespace ChatUi;

namespace {

constexpr auto kSet = 1;
constexpr auto kInRow = 6;
constexpr auto kAnimal = 56;
constexpr auto kCode = 260;
constexpr auto kPatience = 3000;
constexpr auto kQuiet = 4; // The white around a code that cameras need, in its squares.

// In the order of the set. Their places never change.
constexpr const char *kAnimals[] = {
	QT_TRANSLATE_NOOP("QObject", "Goose"), QT_TRANSLATE_NOOP("QObject", "Dove"), QT_TRANSLATE_NOOP("QObject", "Bear"), QT_TRANSLATE_NOOP("QObject", "Cat"),
	QT_TRANSLATE_NOOP("QObject", "Duck"), QT_TRANSLATE_NOOP("QObject", "Panda"), QT_TRANSLATE_NOOP("QObject", "Penguin"), QT_TRANSLATE_NOOP("QObject", "Fox"),
	QT_TRANSLATE_NOOP("QObject", "Rabbit"), QT_TRANSLATE_NOOP("QObject", "Owl"), QT_TRANSLATE_NOOP("QObject", "Frog"), QT_TRANSLATE_NOOP("QObject", "Cow"),
	QT_TRANSLATE_NOOP("QObject", "Dog"), QT_TRANSLATE_NOOP("QObject", "Pig"), QT_TRANSLATE_NOOP("QObject", "Hedgehog"), QT_TRANSLATE_NOOP("QObject", "Otter"),
	QT_TRANSLATE_NOOP("QObject", "Sloth"), QT_TRANSLATE_NOOP("QObject", "Raccoon"), QT_TRANSLATE_NOOP("QObject", "Koala"), QT_TRANSLATE_NOOP("QObject", "Chicken"),
	QT_TRANSLATE_NOOP("QObject", "Seal"), QT_TRANSLATE_NOOP("QObject", "Turtle"), QT_TRANSLATE_NOOP("QObject", "Capybara"), QT_TRANSLATE_NOOP("QObject", "Sheep"),
};

class AnimalButton final : public QAbstractButton {
public:
	AnimalButton(int index, bool now, QColor ring) : _ring(ring), _now(now) {
		const auto words = QObject::tr(kAnimals[index]);
		setObjectName(u"animal-%1"_q.arg(index));
		setAccessibleName(words);
		setToolTip(words);
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::StrongFocus);
		setFixedSize(kAnimal, kAnimal);
		_picture = animalPicture({ { u"kind"_q, u"animal"_q }, { u"set"_q, kSet }, { u"index"_q, index } },
			qRound(kAnimal * devicePixelRatioF()));
	}

private:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		const auto all = QRectF(rect());
		auto disc = QPainterPath();
		disc.addEllipse(all.adjusted(4, 4, -4, -4));
		p.save();
		p.setClipPath(disc);
		p.drawImage(all.adjusted(4, 4, -4, -4), _picture);
		p.restore();
		if (!_now && !hasFocus() && !underMouse()) return;
		p.setPen(QPen(_ring, _now || hasFocus() ? 2 : 1));
		p.drawEllipse(all.adjusted(1, 1, -1, -1));
	}
	void enterEvent(QEnterEvent *) override { update(); }
	void leaveEvent(QEvent *) override { update(); }

	QImage _picture;
	QColor _ring;
	bool _now = false;

};

}

// Black on white, in the dark too: many cameras don’t find it otherwise.
QImage ChatUi::codePicture(const QString &text, int side) {
	const auto code = ChatImageScan::code(text);
	if (code.isNull()) return {};
	const auto across = code.width() + 2 * kQuiet;
	const auto square = std::max(1, side / across);
	auto result = QImage(across * square, across * square, QImage::Format_RGB32);
	result.fill(Qt::white);
	QPainter(&result).drawImage(QRect(kQuiet * square, kQuiet * square, code.width() * square, code.height() * square), code);
	return result;
}

QImage ChatUi::animalPicture(const QJsonObject &avatar, int side) {
	const auto index = avatar[u"index"].toInt(-1);
	if (str(avatar, "kind") != u"animal" || avatar[u"set"].toInt() != kSet || index < 0 || index >= int(std::size(kAnimals)) || side < 1) return {};
	static auto drawn = QHash<std::pair<int, int>, QImage>();
	auto &result = drawn[{ index, side }];
	if (result.isNull()) {
		auto svg = QSvgRenderer(u":/szchat/animal-%1.svg"_q.arg(index));
		if (!svg.isValid()) return {};
		result = QImage(side, side, QImage::Format_ARGB32_Premultiplied);
		result.fill(Qt::transparent);
		auto p = QPainter(&result);
		p.setRenderHint(QPainter::Antialiasing);
		svg.render(&p, QRectF(0, 0, side, side));
	}
	return result;
}

QWidget *PictureDialog::buildAnimals() {
	const auto page = new QWidget();
	const auto box = new QVBoxLayout(page);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(QObject::tr("Choose an animal"), u"title"_q));
	const auto failed = label(QObject::tr("Couldn’t change the picture. Try again."), {}, true);
	failed->setObjectName(u"animalFailed"_q);
	failed->hide();
	_failed.append(failed);
	box->addWidget(failed);
	const auto search = new QLineEdit();
	search->setObjectName(u"searchAnimals"_q);
	search->setPlaceholderText(QObject::tr("Search"));
	search->setAccessibleName(QObject::tr("Search animals"));
	search->setClearButtonEnabled(true);
	box->addWidget(search);
	const auto view = new QScrollArea();
	view->setFrameShape(QFrame::NoFrame);
	view->setWidgetResizable(true);
	view->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto inside = new QWidget();
	const auto rows = new QVBoxLayout(inside);
	rows->setContentsMargins(0, 0, 0, 0);
	const auto grid = new QGridLayout();
	grid->setSpacing(st::unit);
	rows->addLayout(grid);
	const auto none = label(QObject::tr("No animals found"), u"meta"_q);
	none->setObjectName(u"noAnimals"_q);
	none->hide();
	rows->addWidget(none);
	rows->addStretch();
	auto all = QList<AnimalButton*>();
	for (auto i = 0; i != int(std::size(kAnimals)); ++i) {
		const auto one = new AnimalButton(i, i == _change.animal, _c.accent);
		QObject::connect(one, &QAbstractButton::clicked, this, [=, this] {
			save({ { u"kind"_q, u"animal"_q }, { u"set"_q, kSet }, { u"index"_q, i } });
		});
		grid->addWidget(one, i / kInRow, i % kInRow);
		all.append(one);
	}
	QObject::connect(search, &QLineEdit::textChanged, this, [=](const QString &text) {
		const auto words = text.trimmed();
		auto place = 0;
		for (const auto one : all) {
			const auto fits = one->accessibleName().contains(words, Qt::CaseInsensitive);
			grid->removeWidget(one);
			one->setVisible(fits);
			if (!fits) continue;
			grid->addWidget(one, place / kInRow, place % kInRow);
			++place;
		}
		none->setVisible(!place);
	});
	grid->setColumnStretch(kInRow, 1);
	view->setWidget(inside);
	box->addWidget(view, 1);
	const auto foot = new QHBoxLayout();
	const auto back = button(QObject::tr("Back"), u"animalsBack"_q);
	QObject::connect(back, &QPushButton::clicked, this, &PictureDialog::reject);
	foot->addWidget(back);
	foot->addStretch();
	box->addLayout(foot);
	return page;
}

void ChatWindow::State::changeOwnPicture() {
	if (!online || dialog || profileData.isEmpty()) return;
	const auto now = obj(obj(profileData, "picture"), "avatar");
	const auto called = name->text();
	changePicture(w, {
		.name = called,
		.person = true,
		.animal = str(now, "kind") == u"animal" ? now[u"index"].toInt(-1) : -1,
		.face = [=](int size) { return new Avatar(now, called, size); },
		.set = [this](const QJsonObject &value, std::function<void(bool)> done) {
			askQuietly(u"set_picture"_q, {{ u"picture"_q, value }}, [=](bool ok, QJsonObject) { done(ok); });
		},
	});
}

// Under the picture on the Profile page.
void ChatWindow::State::buildOwnRow(QVBoxLayout *box) {
	const auto row = new QHBoxLayout();
	row->setSpacing(st::gap);
	row->setContentsMargins(0, st::gap, 0, st::gap);
	const auto add = [&](const QString &key, const QString &text, const QString &icon, std::function<void()> run, bool main = false) {
		const auto result = control(key, text, std::move(run), main);
		setIcon(result, icon, palette);
		row->addWidget(result, 1);
		result->setEnabled(false); // Until the profile is there.
		own.row.append(result);
		return result;
	};
	// This icon has no room around it, unlike the others.
	add(u"changeOwnPicture"_q, tr("Change picture"), u"picture-camera"_q, [this] { changeOwnPicture(); })->setIconSize({ 16, 16 });
	add(u"showOwnCode"_q, tr("Show QR code"), u"scan"_q, [this] { showOwnCode(); }, true);
	own.rename = add(u"editName"_q, tr("Edit name"), u"new"_q, [this] {
		own.naming->setVisible(own.naming->isHidden());
		if (own.naming->isHidden()) return;
		name->setText(str(obj(profileData, "name"), "value"));
		name->selectAll();
		name->setFocus(Qt::OtherFocusReason);
	});
	box->addLayout(row);
}

void ChatWindow::State::refreshOwn() {
	const auto called = str(obj(profileData, "name"), "value");
	own.heading->setText(legible(called));
	own.heading->setVisible(!called.isEmpty());
	own.rename->setText(called.isEmpty() ? tr("Set name") : tr("Edit name"));
	own.rename->setAccessibleName(own.rename->text());
	for (const auto one : own.row) one->setEnabled(true);
	own.change->setChange(true, palette, !ownPhoto.isEmpty());
	own.change->setAccessibleName(ownPhoto.isEmpty() ? tr("Change picture") : tr("Show picture"));
	if (own.code) own.code();
}

// It holds the username alone, never the invite link: whoever scans it still has to ask.
void ChatWindow::State::showOwnCode() {
	if (dialog) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"ownCode"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(st::sideWidth + 2 * st::margin);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto title = ChatHide::personal(label({}, u"title"_q, true));
	title->setAlignment(Qt::AlignCenter);
	box->addWidget(title);
	const auto code = ChatHide::personal(new QLabel());
	code->setObjectName(u"ownCodePicture"_q);
	code->setAccessibleName(tr("My QR code"));
	code->setAlignment(Qt::AlignCenter);
	box->addWidget(code, 0, Qt::AlignCenter);
	const auto asked = new QWidget();
	const auto question = new QVBoxLayout(asked);
	question->setContentsMargins(0, 0, 0, 0);
	asked->hide();
	box->addWidget(asked);
	const auto username = ChatHide::personal(label({}, u"name"_q, true));
	username->setAlignment(Qt::AlignCenter);
	username->setTextInteractionFlags(Qt::TextSelectableByMouse);
	box->addWidget(username);
	const auto words = label({}, u"meta"_q, true);
	words->setObjectName(u"ownCodeWords"_q);
	words->setAlignment(Qt::AlignCenter);
	box->addWidget(words);
	const auto foot = new QHBoxLayout();
	foot->addWidget(control(u"closeOwnCode"_q, tr("Close"), [popup] { popup->reject(); }));
	foot->addStretch();
	const auto copy = button(tr("Copy username"), u"copyUsername"_q);
	const auto share = button(tr("Share"), u"shareOwnCode"_q, u"primary"_q);
	foot->addWidget(copy);
	foot->addWidget(share);
	box->addLayout(foot);
	const auto given = std::make_shared<QString>();
	const auto drawn = std::make_shared<QJsonObject>(); // Where the library draws the code itself, and what it asks.
	connect(copy, &QPushButton::clicked, copy, [=] {
		QApplication::clipboard()->setText(*given);
		copy->setText(tr("Copied"));
		QTimer::singleShot(2000, copy, [=] { copy->setText(tr("Copy username")); });
	});
	connect(share, &QPushButton::clicked, share, [=, this] {
		const auto file = QDir::temp().filePath(u"SZ Chat QR code.png"_q);
		if (!codePicture(*given, 1024).save(file, "PNG")
			|| !ChatPreview::share(share, file, tr("To add me in SZ Chat, scan this code or enter @%1.").arg(*given))) {
			notify(tr("Couldn’t share the code."));
		}
	});
	own.code = [=, this, guard = QPointer<QDialog>(popup)] {
		if (!guard) return;
		const auto called = str(obj(profileData, "name"), "value");
		title->setText(called.isEmpty() ? tr("My QR code") : legible(called));
		popup->setWindowTitle(tr("My QR code"));
		const auto id = obj(profileData, "id");
		const auto state = str(id, "state");
		// Until it is confirmed it could still become another, so nobody gets to see it.
		const auto open = state == u"waiting" || state == u"setting_up";
		*given = open ? QString() : str(id, "friends_id");
		const auto asks = !obj(*drawn, "question").isEmpty();
		const auto ratio = popup->devicePixelRatioF();
		const auto image = given->isEmpty() || asks ? QImage() : checks.supported
			? squaresPicture(*drawn, qRound(kCode * ratio)) : codePicture(*given, qRound(kCode * ratio));
		const auto ready = !image.isNull();
		asked->setVisible(asks);
		if (ready) {
			auto picture = QPixmap::fromImage(image);
			picture.setDevicePixelRatio(ratio);
			code->setPixmap(picture);
		}
		code->setVisible(ready);
		username->setText(u'@' + *given);
		username->setVisible(ready);
		copy->setVisible(ready);
		share->setVisible(ready);
		const auto note = open ? str(id, "note") : QString();
		words->setVisible(!asks);
		words->setText(!note.isEmpty() ? note
			: ready ? tr("Your friend scans this in SZ Chat to send you a friend request.")
			: tr("Your QR code isn’t ready yet. Connect to the internet and it appears here."));
		popup->adjustSize();
	};
	if (checks.supported) {
		const auto appear = [=, this] {
			if (!popup->isHidden() || heldDialog == popup) return;
			// A call came in between: the page waits behind it, like any other.
			if (!compact && !currentCall.isEmpty()) heldDialog = popup;
			else popup->show();
		};
		checks.code = [=, this, guard = QPointer<QDialog>(popup)](const QJsonObject &data) {
			if (!guard) return;
			const auto before = obj(*drawn, "question");
			*drawn = data;
			if (const auto now = obj(data, "question"); now != before) {
				clear(question);
				if (!now.isEmpty()) question->addWidget(scanQuestion(now));
			}
			if (own.code) own.code();
			appear();
		};
		QTimer::singleShot(kPatience, popup, appear);
		// The library makes a new code each time this page opens, and forgets it some time after.
		connect(popup, &QDialog::finished, this, [this] {
			stop(checks.codeToken);
			checks.code = nullptr;
		});
		stop(checks.codeToken);
		checks.codeToken = host->subscribe(u"my_code"_q);
	}
	own.code();
	// Before the library has given the code, the page would say that it isn’t ready.
	if (!checks.supported) popup->show();
}
