#include "ChatPictures.h"
#include "ChatFindPictureFinish.h"
#include "ChatPreview.h"
#include "ChatSecret.h"
#include "ChatWindowState.h"

#include <QtCore/QBuffer>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QGridLayout>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QRadioButton>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {

constexpr auto kWidth = 420;
constexpr auto kHeight = 620;
constexpr auto kChoices = 250; // For a person, before they choose.
constexpr auto kAnimals = 400;
constexpr auto kFace = 72;
constexpr auto kMade = 180;
constexpr auto kSide = 256; // Of a picture as other devices get it.
constexpr auto kLargest = 48 * 1024;
constexpr auto kInRow = 8;
constexpr auto kWords = 400;

// The words are what screen readers say.
constexpr const char *kIcons[] = {
	QT_TRANSLATE_NOOP("QObject", "Work"), QT_TRANSLATE_NOOP("QObject", "Office"), QT_TRANSLATE_NOOP("QObject", "Home"),
	QT_TRANSLATE_NOOP("QObject", "Family"), QT_TRANSLATE_NOOP("QObject", "Person"), QT_TRANSLATE_NOOP("QObject", "Smile"),
	QT_TRANSLATE_NOOP("QObject", "Heart"), QT_TRANSLATE_NOOP("QObject", "Star"), QT_TRANSLATE_NOOP("QObject", "Gift"),
	QT_TRANSLATE_NOOP("QObject", "Food"), QT_TRANSLATE_NOOP("QObject", "Shopping"), QT_TRANSLATE_NOOP("QObject", "Money"),
	QT_TRANSLATE_NOOP("QObject", "Bank card"), QT_TRANSLATE_NOOP("QObject", "Travel"), QT_TRANSLATE_NOOP("QObject", "Car"),
	QT_TRANSLATE_NOOP("QObject", "Delivery"), QT_TRANSLATE_NOOP("QObject", "Place"), QT_TRANSLATE_NOOP("QObject", "Map"),
	QT_TRANSLATE_NOOP("QObject", "World"), QT_TRANSLATE_NOOP("QObject", "Mountains"), QT_TRANSLATE_NOOP("QObject", "Sun"),
	QT_TRANSLATE_NOOP("QObject", "School"), QT_TRANSLATE_NOOP("QObject", "Notes"), QT_TRANSLATE_NOOP("QObject", "Tasks"),
	QT_TRANSLATE_NOOP("QObject", "Calendar"), QT_TRANSLATE_NOOP("QObject", "Clock"), QT_TRANSLATE_NOOP("QObject", "Health"),
	QT_TRANSLATE_NOOP("QObject", "Pets"), QT_TRANSLATE_NOOP("QObject", "Sport"), QT_TRANSLATE_NOOP("QObject", "Games"),
	QT_TRANSLATE_NOOP("QObject", "Music"), QT_TRANSLATE_NOOP("QObject", "Theater"), QT_TRANSLATE_NOOP("QObject", "Camera"),
	QT_TRANSLATE_NOOP("QObject", "Art"), QT_TRANSLATE_NOOP("QObject", "Tools"), QT_TRANSLATE_NOOP("QObject", "Gear"),
	QT_TRANSLATE_NOOP("QObject", "Computer"), QT_TRANSLATE_NOOP("QObject", "Robot"), QT_TRANSLATE_NOOP("QObject", "Ideas"),
	QT_TRANSLATE_NOOP("QObject", "Charts"), QT_TRANSLATE_NOOP("QObject", "News"), QT_TRANSLATE_NOOP("QObject", "Mail"),
	QT_TRANSLATE_NOOP("QObject", "Phone"), QT_TRANSLATE_NOOP("QObject", "Lock"), QT_TRANSLATE_NOOP("QObject", "Key"),
	QT_TRANSLATE_NOOP("QObject", "Fire"), QT_TRANSLATE_NOOP("QObject", "Energy"), QT_TRANSLATE_NOOP("QObject", "Flag"),
};

QString iconFile(int index) {
	return u"picture-"_q + QString::fromLatin1(kIcons[index]).toLower().replace(u' ', u'-');
}

QPixmap whiteIcon(int index) {
	return TelegramUi::icon(iconFile(index), Qt::white).pixmap({ 96, 96 }, 1.);
}

QImage middle(const QImage &picture, int side) {
	const auto shorter = std::min(picture.width(), picture.height());
	return picture.copy((picture.width() - shorter) / 2, (picture.height() - shorter) / 2, shorter, shorter)
		.scaled(side, side, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
}

}

QStringList ChatUi::pictureIcons() {
	auto result = QStringList();
	for (const auto name : kIcons) result.append(QString::fromLatin1(name));
	return result;
}

// An icon becomes an ordinary picture, so that every device can show it.
QImage ChatUi::iconPicture(int icon, int color) {
	auto result = QImage(kSide, kSide, QImage::Format_RGB32);
	result.fill(QColor::fromRgb(kPictureColors[color].color));
	auto p = QPainter(&result);
	p.setRenderHint(QPainter::SmoothPixmapTransform);
	p.drawPixmap(QRect(kSide / 4, kSide / 4, kSide / 2, kSide / 2), whiteIcon(icon));
	return result;
}

QJsonObject ChatUi::pictureField(const QImage &picture) {
	auto flat = QImage(kSide, kSide, QImage::Format_RGB32);
	flat.fill(Qt::white);
	QPainter(&flat).drawImage(0, 0, middle(picture, kSide));
	auto bytes = QByteArray();
	for (const auto quality : { 92, 84, 74, 60, 40 }) {
		bytes.clear();
		auto buffer = QBuffer(&bytes);
		buffer.open(QBuffer::WriteOnly);
		flat.save(&buffer, "JPG", quality);
		if (bytes.size() <= kLargest) break;
	}
	return { { u"kind"_q, u"image"_q }, { u"data_base64"_q, QString::fromLatin1(bytes.toBase64()) } };
}

namespace {

// One color, or one icon on the chosen color.
class Option final : public QRadioButton {
public:
	Option(const char *name, QColor color, int icon, QColor ring) : _color(color), _ring(ring), _icon(icon) {
		const auto words = QObject::tr(name);
		setAccessibleName(words);
		setToolTip(words);
		setObjectName((icon < 0 ? u"color-"_q : u"icon-"_q) + QString::fromLatin1(name));
		setCursor(Qt::PointingHandCursor);
		setFixedSize(st::smallAvatar, st::smallAvatar);
	}
	void setColor(QColor color) {
		_color = color;
		update();
	}

private:
	bool hitButton(const QPoint &point) const override {
		return rect().contains(point);
	}
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		const auto ringed = hasFocus() || (_icon >= 0 && isChecked());
		const auto inset = _icon < 0 ? 6. : ringed ? 4. : 1.;
		p.setPen(Qt::NoPen);
		p.setBrush(_color);
		p.drawEllipse(QRectF(rect()).adjusted(inset, inset, -inset, -inset));
		const auto side = width() / 2;
		const auto inner = QRect((width() - side) / 2, (height() - side) / 2, side, side);
		if (_icon >= 0) p.drawPixmap(inner, whiteIcon(_icon));
		else if (isChecked()) TelegramUi::icon(u"check"_q, Qt::white).paint(&p, inner);
		if (!ringed) return;
		p.setPen(QPen(_ring, 2));
		p.setBrush(Qt::NoBrush);
		p.drawEllipse(QRectF(rect()).adjusted(1, 1, -1, -1));
	}

	QColor _color, _ring;
	int _icon = -1;

};

}

// What a model made, or that it is still at it.
class PictureDialog::Preview final : public QWidget {
public:
	Preview(const Colors &c) : _c(c) {
		setFixedSize(kMade, kMade);
		connect(&_turn, &QTimer::timeout, this, [this] {
			_angle = (_angle + 6) % 360;
			update();
		});
	}
	void show(const QImage &picture, bool busy) {
		_picture = picture.isNull() ? QImage() : middle(picture, kMade * 2);
		if (busy) _turn.start(16);
		else _turn.stop();
		_busy = busy;
		setVisible(busy || !_picture.isNull());
		update();
	}

private:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		auto disc = QPainterPath();
		disc.addEllipse(rect());
		p.fillPath(disc, _c.wash);
		if (!_picture.isNull()) {
			p.setClipPath(disc);
			p.setOpacity(_busy ? .35 : 1.);
			p.drawImage(rect(), _picture);
			p.setOpacity(1.);
			p.setClipping(false);
		}
		if (!_busy) return;
		const auto side = double(st::avatar);
		p.setPen(QPen(_c.accent, st::unit, Qt::SolidLine, Qt::RoundCap));
		p.drawArc(QRectF((width() - side) / 2, (height() - side) / 2, side, side), -_angle * 16, 270 * 16);
	}

	Colors _c;
	QImage _picture;
	QTimer _turn;
	int _angle = 0;
	bool _busy = false;

};

PictureDialog::PictureDialog(QWidget *parent, PictureChange change, const Colors &c)
: QDialog(parent), _change(std::move(change)), _c(c) {
	setObjectName(u"pictureDialog"_q);
	setAttribute(Qt::WA_DeleteOnClose);
	setWindowModality(Qt::WindowModal);
	setWindowTitle(QObject::tr("Change picture"));
	// As high as it needs, within the window. What doesn’t fit can be scrolled to.
	setFixedWidth(kWidth);
	resize(kWidth, std::min(kHeight, parent->window()->height()));
	const auto box = new QVBoxLayout(this);
	box->setContentsMargins(0, 0, 0, 0);
	_pages = new QStackedWidget();
	box->addWidget(_pages);
	_pages->addWidget(buildFirst());
	if (_change.person) {
		_pages->addWidget(buildAnimals());
		setFixedHeight(kChoices);
		return;
	}
	_pages->addWidget(buildMaking());
	connect(_change.models, &PictureModels::changed, this, &PictureDialog::showModel);
}

PictureDialog::~PictureDialog() {
	delete _finder;
	if (_job) delete _job;
}

void PictureDialog::reject() {
	if (_saving) return;
	if (_job || (_finder && _finder->busy())) _stop->click();
	else if (_pages->currentIndex()) {
		_pages->setCurrentIndex(0);
		if (_change.person) setFixedHeight(kChoices);
	}
	else QDialog::reject();
}

QWidget *PictureDialog::buildFirst() {
	const auto page = new QWidget();
	const auto box = new QVBoxLayout(page);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto head = new QHBoxLayout();
	head->setSpacing(st::inset);
	_face = _change.face(kFace);
	_next = new Avatar({}, _change.name, kFace);
	_next->setObjectName(u"nextPicture"_q);
	_next->hide();
	head->addWidget(_face);
	head->addWidget(_next);
	head->addWidget(ChatHide::personal(label(_change.name, u"title"_q, true)), 1);
	box->addLayout(head);
	const auto failed = label(QObject::tr("Couldn’t change the picture. Try again."), {}, true);
	failed->setObjectName(u"pictureFailed"_q);
	failed->hide();
	_failed.append(failed);
	box->addWidget(failed);

	const auto view = new QScrollArea();
	view->setFrameShape(QFrame::NoFrame);
	view->setWidgetResizable(true);
	view->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto inside = new QWidget();
	const auto rows = new QVBoxLayout(inside);
	rows->setContentsMargins(0, 0, 0, 0);
	rows->setSpacing(st::unit);
	const auto choice = [&](const QString &name, const QString &words, const QString &icon, std::function<void()> act) {
		const auto result = button(words, name);
		result->setIcon(TelegramUi::icon(icon, _c.ink));
		result->setIconSize({ st::icon, st::icon });
		QObject::connect(result, &QPushButton::clicked, this, std::move(act));
		rows->addWidget(result, 0, Qt::AlignLeft);
		_choices.append(result);
	};
	choice(u"choosePhoto"_q, _change.person ? QObject::tr("Choose a photo") : QObject::tr("Choose photo"), u"picture-camera"_q, [this] { choosePhoto(); });
	if (_change.person) {
		choice(u"chooseAnimal"_q, QObject::tr("Choose an animal"), u"picture-pets"_q, [this] {
			setFixedHeight(std::min(kAnimals, parentWidget()->window()->height()));
			_pages->setCurrentIndex(1);
		});
	} else choice(u"generatePicture"_q, QObject::tr("Find or generate a picture"), u"picture-art"_q, [this] {
		_change.models->load();
		showModel();
		showFound();
		_change.loadEyes([this, guard = QPointer<QDialog>(this)] { if (guard) showFound(); });
		showMaking();
		_pages->setCurrentIndex(1);
		_words->setFocus();
	});
	if (_change.own) {
		choice(u"removePicture"_q, QObject::tr("Remove picture"), u"delete"_q, [this] { save({ { u"kind"_q, u"none"_q } }); });
	}
	const auto caption = label(QObject::tr("Icons"), u"section"_q);
	caption->setContentsMargins(0, st::gap, 0, 0);
	rows->addWidget(caption);
	const auto colors = new QWidget();
	const auto line = new QGridLayout(colors);
	line->setContentsMargins(0, 0, 0, 0);
	line->setSpacing(st::unit);
	const auto icons = new QWidget();
	const auto grid = new QGridLayout(icons);
	grid->setContentsMargins(0, 0, 0, 0);
	grid->setSpacing(st::unit);
	auto drawn = QList<Option*>();
	for (auto i = 0; i != int(std::size(kIcons)); ++i) {
		const auto option = new Option(kIcons[i], QColor::fromRgb(kPictureColors[_color].color), i, _c.text);
		grid->addWidget(option, i / kInRow, i % kInRow);
		QObject::connect(option, &QRadioButton::toggled, this, [=, this](bool on) { if (on) pick(i); });
		drawn.append(option);
	}
	for (auto i = 0; i != int(std::size(kPictureColors)); ++i) {
		const auto color = QColor::fromRgb(kPictureColors[i].color);
		const auto option = new Option(kPictureColors[i].name, color, -1, _c.text);
		option->setChecked(!i);
		line->addWidget(option, 0, i);
		QObject::connect(option, &QRadioButton::toggled, this, [=, this](bool on) {
			if (!on) return;
			_color = i;
			for (const auto icon : drawn) icon->setColor(color);
			if (_icon >= 0) pick(_icon);
		});
	}
	rows->addWidget(colors, 0, Qt::AlignLeft);
	rows->addWidget(icons, 0, Qt::AlignLeft);
	if (_change.person) for (const auto part : { static_cast<QWidget*>(caption), colors, icons }) part->hide();
	rows->addStretch();
	view->setWidget(inside);
	box->addWidget(view, 1);

	const auto foot = new QHBoxLayout();
	const auto cancel = button(QObject::tr("Cancel"), u"cancelPicture"_q);
	QObject::connect(cancel, &QPushButton::clicked, this, &PictureDialog::reject);
	foot->addWidget(cancel);
	foot->addStretch();
	_use = button(QObject::tr("Use"), u"usePicture"_q, u"primary"_q);
	_use->hide();
	QObject::connect(_use, &QPushButton::clicked, this, [this] {
		use(_photo.isNull() ? iconPicture(_icon, _color) : _photo);
	});
	foot->addWidget(_use);
	box->addLayout(foot);
	return page;
}

QWidget *PictureDialog::buildMaking() {
	const auto page = new QWidget();
	const auto whole = new QVBoxLayout(page);
	whole->setContentsMargins(st::margin, st::inset, st::margin, st::margin);
	whole->setSpacing(st::gap);
	const auto head = new QHBoxLayout();
	_back = iconButton(u"pictureBack"_q, QObject::tr("Back"), u"back"_q);
	setIcon(_back, u"back"_q, _c);
	QObject::connect(_back, &QPushButton::clicked, this, [this] { _pages->setCurrentIndex(0); });
	head->addWidget(_back);
	head->addWidget(label(QObject::tr("Find or generate a picture"), u"title"_q), 1);
	whole->addLayout(head);
	_view = new QScrollArea();
	_view->setFrameShape(QFrame::NoFrame);
	_view->setWidgetResizable(true);
	_view->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	const auto inside = new QWidget();
	const auto box = new QVBoxLayout(inside);
	box->setContentsMargins(0, st::unit, st::inset, 0);
	box->setSpacing(st::gap);
	_finder = new PictureFinder(this, { .group = _change.group, .name = _change.name, .dark = _c.dark }, [this] {
		if (!_finder->busy() && _finder->problem().isEmpty() && !_finder->stopped()) _found = true;
		showMaking();
	});
	const auto pictures = new QHBoxLayout();
	pictures->setSpacing(st::margin);
	_preview = new Preview(_c);
	_preview->setObjectName(u"madePicture"_q);
	// As it will look in the list.
	_small = new Avatar({}, {}, st::avatar);
	_small->setObjectName(u"smallPicture"_q);
	pictures->addStretch();
	pictures->addWidget(_preview);
	pictures->addWidget(_small);
	pictures->addStretch();
	box->addLayout(pictures);
	_state = label({}, u"meta"_q, true);
	_state->setObjectName(u"pictureState"_q);
	_state->setAlignment(Qt::AlignCenter);
	box->addWidget(_state);
	_problem = label({}, {}, true);
	_problem->setObjectName(u"pictureProblem"_q);
	box->addWidget(_problem);
	_newKey = button(QObject::tr("Enter another key"), u"anotherKey"_q);
	QObject::connect(_newKey, &QPushButton::clicked, this, [this] {
		if (_finder->keyRefused()) withKey([this](const QString &key) { find(key); }, true);
		else withKey([this](const QString &key) { make(key); }, true);
	});
	box->addWidget(_newKey, 0, Qt::AlignLeft);
	_cost = label({}, u"meta"_q, true);
	_cost->setObjectName(u"pictureCost"_q);
	_cost->setAlignment(Qt::AlignCenter);
	box->addWidget(_cost);
	box->addWidget(label(QObject::tr("Describe the picture"), u"section"_q));
	_words = new QPlainTextEdit(_change.name);
	_words->setObjectName(u"pictureWords"_q);
	_words->setAccessibleName(QObject::tr("Describe the picture"));
	_words->setTabChangesFocus(true);
	_words->setFixedHeight(st::row + st::gap);
	_words->setStyleSheet(u"QPlainTextEdit { background: %1; border-radius: %2px; }"_q.arg(_c.wash.name()).arg(st::radius));
	QObject::connect(_words, &QPlainTextEdit::textChanged, this, [this] {
		const auto all = _words->toPlainText().toUcs4();
		if (all.size() > kWords) {
			auto cursor = _words->textCursor();
			const auto kept = QString::fromUcs4(reinterpret_cast<const char32_t*>(all.constData()), kWords);
			const auto place = std::min(cursor.position(), int(kept.size()));
			const auto blocked = QSignalBlocker(_words);
			_words->setPlainText(kept);
			cursor = _words->textCursor();
			cursor.setPosition(place);
			_words->setTextCursor(cursor);
		}
		showMaking();
	});
	box->addWidget(_words);
	_told = label({}, u"meta"_q, true);
	_told->setObjectName(u"pictureTold"_q);
	box->addWidget(_told);
	const auto model = new QHBoxLayout();
	const auto lines = new QVBoxLayout();
	lines->setSpacing(st::line);
	_model = label({}, u"name"_q, true);
	_model->setObjectName(u"pictureModel"_q);
	_detail = label({}, u"meta"_q, true);
	lines->addWidget(_model);
	lines->addWidget(_detail);
	model->addLayout(lines, 1);
	_other = button(QObject::tr("Change"), u"changePictureModel"_q);
	_other->setAccessibleName(QObject::tr("Choose a model"));
	QObject::connect(_other, &QPushButton::clicked, this, [this] {
		_change.chooseModel(this, _change.models->chosen(), [this, guard = QPointer<QDialog>(this)](const QString &id) {
			if (!guard) return;
			PictureModels::choose(id);
			showModel();
		});
	});
	model->addWidget(_other);
	box->addLayout(model);
	box->addStretch();
	_view->setWidget(inside);
	whole->addWidget(_view, 1);
	const auto failed = label(QObject::tr("Couldn’t change the picture. Try again."), {}, true);
	failed->hide();
	_failed.append(failed);
	whole->addWidget(failed);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	_stop = button(QObject::tr("Stop"), u"stopPicture"_q);
	QObject::connect(_stop, &QPushButton::clicked, this, [this] {
		if (_finder->busy()) return _finder->stop();
		if (_job) delete _job;
		_stopped = true;
		showMaking();
	});
	foot->addWidget(_stop);
	_find = button({}, u"findPicture"_q);
	QObject::connect(_find, &QPushButton::clicked, this, [this] { withKey([this](const QString &key) { find(key); }); });
	foot->addWidget(_find);
	_make = button({}, u"makePicture"_q);
	QObject::connect(_make, &QPushButton::clicked, this, [this] { withKey([this](const QString &key) { make(key); }); });
	foot->addWidget(_make);
	_take = button(QObject::tr("Use"), u"useMade"_q, u"primary"_q);
	QObject::connect(_take, &QPushButton::clicked, this, [this] { use(_found ? _finder->picture() : _made.image); });
	foot->addWidget(_take);
	whole->addLayout(foot);
	return page;
}

void PictureDialog::choosePhoto() {
	const auto file = QFileDialog::getOpenFileName(this, QObject::tr("Choose photo"), {},
		QObject::tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp)"_q);
	if (file.isEmpty()) return;
	const auto photo = ChatPreview::chosen(file, 1024);
	_failed.first()->setText(photo.isNull() ? QObject::tr("Couldn’t open this picture. Choose another one.")
		: QObject::tr("Couldn’t change the picture. Try again."));
	_failed.first()->setVisible(photo.isNull());
	if (photo.isNull()) return;
	_photo = middle(photo, kSide);
	_next->setPicture(_photo);
	_face->hide();
	_next->show();
	_use->show();
}

void PictureDialog::pick(int icon) {
	_icon = icon;
	_photo = {};
	_failed.first()->hide();
	_next->setPicture({});
	_next->setIcon(iconFile(icon), QColor::fromRgb(kPictureColors[_color].color), Qt::white);
	_face->hide();
	_next->show();
	_use->show();
}

void PictureDialog::use(const QImage &picture) {
	save(pictureField(picture));
}

void PictureDialog::save(const QJsonObject &picture) {
	if (_saving) return;
	_saving = true;
	for (const auto line : _failed) line->hide();
	setEnabled(false);
	_change.set(picture, [this, guard = QPointer<QDialog>(this)](bool ok) {
		if (!guard) return;
		_saving = false;
		setEnabled(true);
		if (ok) return done(Accepted);
		_failed.first()->setText(QObject::tr("Couldn’t change the picture. Try again."));
		_failed.at(_pages->currentIndex())->show();
	});
}

QString PictureDialog::words() const {
	return _words->toPlainText().trimmed();
}

// Asks for a key where there is none, and goes on by itself.
void PictureDialog::withKey(std::function<void(QString)> go, bool another) {
	const auto key = _change.key();
	if (!key.isEmpty() && !another) return go(key);
	_change.askKey(this, [go = std::move(go), guard = QPointer<QDialog>(this)](const QString &entered) {
		if (guard) go(entered);
	});
}

void PictureDialog::find(const QString &key) {
	if (_job || _finder->busy() || key.isEmpty() || (words().isEmpty() && _change.name.isEmpty())) return;
	_stopped = false;
	_made.problem.clear();
	_failed.last()->hide();
	_view->verticalScrollBar()->setValue(0);
	_finder->start(words(), key, _change.eyes());
}

void PictureDialog::make(const QString &key) {
	if (_job || _finder->busy() || key.isEmpty() || words().isEmpty()) return;
	_stopped = false;
	_finder->quiet();
	_view->verticalScrollBar()->setValue(0);
	_made.problem.clear();
	_failed.last()->hide();
	_job = _change.models->make(key, _change.models->chosen(), words(), [this, guard = QPointer<QDialog>(this)](const MadePicture &made) {
		if (!guard) return;
		_job = nullptr;
		if (made.problem.isEmpty()) {
			_made = made;
			_found = false;
		} else {
			// The one before stays.
			_made.problem = made.problem;
			_made.key = made.key;
		}
		showMaking();
	});
	showMaking();
}

void PictureDialog::showMaking() {
	const auto making = !_job.isNull(), finding = _finder->busy();
	const auto busy = making || finding;
	const auto &image = _found ? _finder->picture() : _made.image;
	const auto there = !image.isNull();
	_preview->show(image, busy);
	_preview->setAccessibleName(_found ? QObject::tr("The picture that was found") : QObject::tr("The generated picture"));
	_small->setVisible(there);
	if (there) {
		auto small = QImage(st::avatar * 2, st::avatar * 2, QImage::Format_RGB32);
		small.fill(_c.wash);
		auto p = QPainter(&small);
		p.setOpacity(busy ? .35 : 1.);
		p.drawImage(0, 0, middle(image, small.width()));
		p.end();
		_small->setPicture(small);
	}
	_state->setText(making ? QObject::tr("This can take a minute or two.") : finding ? QObject::tr("Looking for a picture that fits…")
		: !there ? QString() : _found ? QObject::tr("From %1").arg(_finder->site())
		: _made.cost.isEmpty() ? QString() : QObject::tr("This picture cost %1.").arg(_made.cost));
	_state->setVisible(!_state->text().isEmpty());
	_problem->setText(busy ? QString() : _stopped || _finder->stopped() ? QObject::tr("Stopped. OpenRouter may still charge for it.")
		: _finder->problem().isEmpty() ? _made.problem : _finder->problem());
	_problem->setVisible(!_problem->text().isEmpty());
	_newKey->setVisible(!busy && !_stopped && !_finder->stopped() && (_finder->keyRefused() || (!_made.problem.isEmpty() && _made.key)));
	_cost->setText(!busy && !_finder->cost().isEmpty() && ((there && _found) || !_finder->problem().isEmpty())
		? QObject::tr("This search cost %1.").arg(_finder->cost()) : QString());
	_cost->setVisible(!_cost->text().isEmpty());
	_words->setEnabled(!busy);
	_other->setEnabled(!busy);
	_back->setEnabled(!busy);
	_stop->setVisible(busy);
	const auto described = !words().isEmpty();
	const auto named = [](QPushButton *view, const QString &text) {
		view->setText(text);
		view->setAccessibleName(text);
	};
	const auto kind = [](QPushButton *view, const QString &kind) {
		if (view->property("kind").toString() == kind) return;
		view->setProperty("kind", kind);
		view->style()->unpolish(view);
		view->style()->polish(view);
	};
	named(_find, _found && _finder->same(words()) ? QObject::tr("Another one") : QObject::tr("Find"));
	_find->setVisible(!busy);
	_find->setEnabled(described || !_change.name.isEmpty());
	kind(_find, there ? QString() : u"primary"_q);
	named(_make, there && !_found ? QObject::tr("Try again") : QObject::tr("Generate"));
	_make->setVisible(!busy);
	_make->setEnabled(described);
	_take->setVisible(!busy && there);
}

// What leaves this computer, before the first click.
void PictureDialog::showFound() {
	const auto eyes = _change.eyes();
	const auto price = eyes.price.isEmpty() ? QString() : eyes.price.startsWith(u'$') ? QObject::tr(", usually for about %1 each time").arg(eyes.price)
		: QObject::tr(", usually for %1 each time").arg(eyes.price);
	const auto what = _change.name.isEmpty() ? QObject::tr("your description") : _change.group
		? QObject::tr("your description and the name of the group") : QObject::tr("your description and the name of the folder");
	_told->setText(QObject::tr("“Find” has %1 choose a picture from the internet%2. OpenRouter and the company behind %1 get %3. "
		"Bing and Openverse get only a few search words. The pictures are loaded from the websites they are on.").arg(eyes.name, price, what)
		+ u"\n\n"_q + QObject::tr("“Generate” makes a new picture. OpenRouter and the company behind the model below get your description.")
		+ u"\n\n"_q + QObject::tr("We ask OpenRouter and these companies not to keep any of it."));
}

void PictureDialog::showModel() {
	const auto id = _change.models->chosen();
	auto name = id;
	auto detail = QObject::tr("Model");
	for (const auto &model : _change.models->list()) {
		if (model.id != id) continue;
		name = model.name;
		if (!model.detail().isEmpty()) detail = model.detail();
	}
	_model->setText(name);
	_detail->setText(detail);
}

void ChatWindow::State::changePicture(QWidget *over, PictureChange change) {
	if (!pictureModels) pictureModels = new PictureModels(this);
	change.models = pictureModels;
	change.key = [this] {
		return translationKey();
	};
	change.askKey = [this](QDialog *popup, std::function<void(QString)> done) { askKey(popup, std::move(done)); };
	change.chooseModel = [this](QDialog *popup, const QString &now, std::function<void(QString)> done) {
		chooseModel(popup, now, std::move(done), pictureModels);
	};
	change.eyes = [this] { return pictureEyes(assistantModels, assistantModel); };
	change.loadEyes = [this](std::function<void()> done) { loadModels([=](bool) { done(); }); };
	const auto popup = new PictureDialog(over, std::move(change), palette);
	if (!dialog) dialog = popup;
	popup->show();
}

// For something that isn’t made yet. The picture waits in `next` until it is.
void ChatWindow::State::pickPicture(QWidget *over, const QString &name, std::shared_ptr<NextPicture> next, bool group) {
	changePicture(over, {
		.name = name,
		.group = group,
		.own = !next->field.isEmpty(),
		.face = [=](int size) {
			const auto result = new Avatar({}, name, size);
			next->show(result);
			return result;
		},
		.set = [=](const QJsonObject &value, std::function<void(bool)> done) {
			next->field = str(value, "kind") == u"none" ? QJsonObject() : value;
			next->changed();
			done(true);
		},
	});
}

// The key for everything that uses OpenRouter.
void ChatWindow::State::askKey(QWidget *over, std::function<void(QString)> done) {
	const auto popup = new QDialog(over);
	popup->setObjectName(u"keyDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("OpenRouter key"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setFixedWidth(kWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	box->addWidget(label(ChatSecret::kept()
		? tr("Create a key at openrouter.ai/keys. It is saved on this computer. The assistant, translations and pictures you find or generate use its credit.")
		: tr("Create a key at openrouter.ai/keys. SZ Chat keeps it until you quit. The assistant, translations and pictures you find or generate use its credit."),
		{}, true));
	const auto key = new QLineEdit();
	key->setObjectName(u"pictureKey"_q);
	key->setAccessibleName(tr("OpenRouter key"));
	key->setPlaceholderText(tr("Paste your key"));
	key->setEchoMode(QLineEdit::Password);
	key->setMaxLength(512);
	box->addWidget(key);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	foot->addWidget(control(u"cancelKey"_q, tr("Cancel"), [popup] { popup->reject(); }));
	const auto save = control(u"saveKey"_q, tr("Save"), [=, this] {
		const auto entered = key->text().trimmed();
		if (!keepKey(entered)) return;
		popup->accept();
		done(entered);
	}, true);
	save->setDefault(true);
	save->setEnabled(false);
	connect(key, &QLineEdit::textChanged, save, [=] { save->setEnabled(!key->text().trimmed().isEmpty()); });
	foot->addWidget(save);
	box->addLayout(foot);
	popup->show();
	key->setFocus();
}
