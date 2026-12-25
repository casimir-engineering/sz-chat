#include "ChatBackground.h"
#include "ChatHide.h"
#include "ChatPreview.h"
#include "ChatStyle.h"

#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QPointer>
#include <QtCore/QSaveFile>
#include <QtCore/QSettings>
#include <QtCore/QStandardPaths>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QAbstractButton>
#include <QtWidgets/QButtonGroup>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QDialog>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QGridLayout>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QVBoxLayout>
#include <algorithm>
#include <memory>

using namespace ChatUi;

namespace ChatBackground {
namespace {

constexpr auto kSetting = u"chatBackground";
constexpr auto kPhoto = u"photo";
constexpr auto kBlur = u"chatBackgroundBlur";
constexpr auto kLongest = 2560;

QString file() {
	return QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation) + u"/Chat background.jpg"_q;
}

struct Kept {
	bool read = false;
	QImage image;
	QImage soft; // Once it was wanted.
};

Kept &kept() {
	static auto result = Kept();
	return result;
}

bool blurred() {
	return QSettings().value(kBlur, false).toBool();
}

// Every dot becomes the middle of those up to `reach` beside it. Beyond the edge its last dot goes on.
void smear(const QRgb *from, QRgb *to, int count, int step, int reach) {
	const auto at = [&](int i) { return from[std::clamp(i, 0, count - 1) * step]; };
	auto red = 0, green = 0, blue = 0;
	const auto add = [&](QRgb dot, int sign) {
		red += sign * qRed(dot);
		green += sign * qGreen(dot);
		blue += sign * qBlue(dot);
	};
	const auto all = 2 * reach + 1;
	for (auto i = -reach; i <= reach; ++i) add(at(i), 1);
	for (auto i = 0; i != count; ++i) {
		to[i * step] = qRgb(red / all, green / all, blue / all);
		add(at(i + reach + 1), 1);
		add(at(i - reach), -1);
	}
}

// One choice: how it looks, with its name below.
class Swatch final : public QAbstractButton, public ChatHide::Personal {
public:
	Swatch(Tone tone, bool dark) : _tone(std::move(tone)), _dark(dark) {
		setObjectName(u"background-"_q + (_tone.key.isEmpty() ? u"Standard"_q : _tone.key));
		setAccessibleName(_tone.name);
		setCheckable(true);
		setCursor(Qt::PointingHandCursor);
		setFocusPolicy(Qt::StrongFocus);
		setFixedSize(kWidth, kHeight + QFontMetrics(ChatUi::font(st::small)).height() + st::unit);
	}

	void setPhoto(QImage photo) {
		_photo = std::move(photo);
		update();
	}

	QRegion personal() const override {
		return _photo.isNull() ? QRegion() : QRegion(0, 0, width(), kHeight);
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		const auto accent = QColor(_dark ? 0x6AB3F3 : 0x156BA4);
		const auto ink = ChatUi::colors(_dark).text;
		const auto area = QRectF(0, 0, width(), kHeight).adjusted(2, 2, -2, -2);
		auto shape = QPainterPath();
		shape.addRoundedRect(area, 8, 8);
		p.save();
		p.setClipPath(shape);
		if (_photo.isNull()) p.fillRect(area, brush(_tone, _dark, QSize(width(), kHeight)));
		else paintPhoto(p, _photo, QSize(width(), kHeight), _dark);
		p.restore();
		auto edge = ink;
		edge.setAlpha(40);
		p.setPen(isChecked() || hasFocus() ? QPen(accent, isChecked() ? 3 : 1.5) : QPen(edge, 1));
		p.drawPath(shape);
		p.setPen(ink);
		p.setFont(ChatUi::font(st::small, isChecked()));
		p.drawText(QRect(0, kHeight, width(), height() - kHeight), Qt::AlignCenter,
			p.fontMetrics().elidedText(_tone.name, Qt::ElideRight, width()));
	}

private:
	static constexpr auto kWidth = 60;
	static constexpr auto kHeight = 44;
	const Tone _tone;
	const bool _dark;
	QImage _photo;

};

}

QList<Tone> tones() {
	return {
		{ {}, QObject::tr("Standard"), { 0xd3e9d9, 0xd6e8f4 }, { 0x0e1720, 0x12212f } },
		{ u"Blue"_q, QObject::tr("Blue"), { 0xd3e4f7, 0xb7d0ee }, { 0x14233c, 0x0c1628 } },
		{ u"Purple"_q, QObject::tr("Purple"), { 0xe6def6, 0xcfc6ec }, { 0x251d3b, 0x161126 } },
		{ u"Pink"_q, QObject::tr("Pink"), { 0xf8dfe7, 0xeec7d6 }, { 0x351c28, 0x201119 } },
		{ u"Orange"_q, QObject::tr("Orange"), { 0xfbe6d2, 0xf3cfb0 }, { 0x35241a, 0x1f150f } },
		{ u"Yellow"_q, QObject::tr("Yellow"), { 0xf8f0cf, 0xebdfae }, { 0x2e2a18, 0x1b180d } },
		{ u"Green"_q, QObject::tr("Green"), { 0xdcefcf, 0xbfe0b6 }, { 0x1b2e1c, 0x0f1b11 } },
		{ u"Gray"_q, QObject::tr("Gray"), { 0xe9ebee, 0xd5d9de }, { 0x1f2226, 0x121416 } },
	};
}

QBrush brush(const Tone &tone, bool dark, QSize size) {
	auto result = QLinearGradient(0, 0, size.width(), size.height());
	const auto &from = dark ? tone.night : tone.day;
	result.setColorAt(0., QColor(from[0]));
	result.setColorAt(1., QColor(from[1]));
	return result;
}

QString chosen() {
	const auto result = QSettings().value(kSetting).toString();
	return result != kPhoto || !photo().isNull() ? result : QString();
}

const QImage &photo() {
	auto &now = kept();
	if (!now.read) {
		now.read = true;
		if (QSettings().value(kSetting).toString() == kPhoto) now.image = QImage(file(), "JPG");
	}
	return now.image;
}

QImage soft(const QImage &photo) {
	if (photo.isNull()) return {};
	// Smaller first: nothing fine is left of it anyway.
	constexpr auto kSide = 900;
	auto now = (std::max(photo.width(), photo.height()) > kSide
		? photo.scaled(kSide, kSide, Qt::KeepAspectRatio, Qt::SmoothTransformation)
		: photo).convertToFormat(QImage::Format_RGB32);
	auto next = QImage(now.size(), now.format());
	const auto width = now.width(), height = now.height();
	const auto step = int(now.bytesPerLine() / sizeof(QRgb));
	// Three times in a row looks like a soft lens.
	for (const auto reach : { 12, 12, 11 }) {
		const auto a = reinterpret_cast<QRgb*>(now.bits()), b = reinterpret_cast<QRgb*>(next.bits());
		for (auto y = 0; y != height; ++y) smear(a + y * step, b + y * step, width, 1, reach);
		for (auto x = 0; x != width; ++x) smear(b + x, a + x, height, step, reach);
	}
	return now;
}

QImage shown() {
	if (photo().isNull() || !blurred()) return photo();
	auto &now = kept();
	if (now.soft.isNull()) now.soft = soft(now.image);
	return now.soft;
}

void setTone(const QString &key) {
	QSettings().setValue(kSetting, key);
	kept() = { true, {}, {} };
	QFile::remove(file());
}

bool setPhoto(const QImage &photo) {
	if (photo.isNull()) return false;
	// What is see-through in it gets white behind it.
	auto flat = QImage(photo.size(), QImage::Format_RGB32);
	flat.fill(Qt::white);
	QPainter(&flat).drawImage(0, 0, photo);
	const auto path = file();
	QDir().mkpath(QFileInfo(path).path());
	auto out = QSaveFile(path);
	if (!out.open(QIODevice::WriteOnly)) return false;
	out.setPermissions(QFile::ReadOwner | QFile::WriteOwner);
	if (!flat.save(&out, "JPG", 90) || !out.commit()) return false;
	kept() = { true, std::move(flat), {} };
	QSettings().setValue(kSetting, QString(kPhoto));
	return true;
}

void paintPhoto(QPainter &p, const QImage &photo, QSize size, bool dark) {
	const auto whole = QSizeF(photo.size());
	const auto part = QSizeF(size).scaled(whole, Qt::KeepAspectRatio);
	const auto from = QRectF(QPointF((whole.width() - part.width()) / 2, (whole.height() - part.height()) / 2), part);
	p.setRenderHint(QPainter::SmoothPixmapTransform);
	p.drawImage(QRectF(QPointF(), QSizeF(size)), photo, from);
	// By night a bright photo would outshine the messages.
	if (dark) p.fillRect(QRect(QPoint(), size), QColor(0, 0, 0, 115));
}

QString title() {
	const auto now = chosen();
	if (now == kPhoto) return QObject::tr("Photo");
	const auto all = tones();
	const auto tone = std::find_if(all.begin(), all.end(), [&](const Tone &one) { return one.key == now; });
	return (tone == all.end() ? all.front() : *tone).name;
}

void choose(QWidget *over, bool dark, std::function<void()> changed) {
	const auto window = new QDialog(over);
	window->setObjectName(u"backgroundDialog"_q);
	window->setAttribute(Qt::WA_DeleteOnClose);
	window->setWindowTitle(QObject::tr("Chat background"));
	window->setWindowModality(Qt::WindowModal);
	const auto box = new QVBoxLayout(window);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto grid = new QGridLayout();
	grid->setSpacing(st::gap);
	const auto group = new QButtonGroup(window);
	const auto before = chosen();
	auto count = 0;
	const auto place = [&](Swatch *swatch) {
		constexpr auto kColumns = 5;
		grid->addWidget(swatch, count / kColumns, count % kColumns);
		++count;
		group->addButton(swatch);
	};
	for (const auto &tone : tones()) {
		const auto swatch = new Swatch(tone, dark);
		swatch->setProperty("tone", tone.key);
		swatch->setChecked(tone.key == before);
		place(swatch);
	}
	const auto own = new Swatch({ QString(kPhoto), QObject::tr("Photo"), {}, {} }, dark);
	own->setProperty("tone", QString(kPhoto));
	own->setPhoto(shown());
	place(own);
	own->setChecked(before == kPhoto);
	box->addLayout(grid);
	// Only now it has a window to be in.
	own->setVisible(before == kPhoto);
	const auto another = [=] {
		return own->isHidden() ? QObject::tr("Choose a photo…") : QObject::tr("Choose another photo…");
	};
	const auto pick = button(another(), u"backgroundPhoto"_q);
	box->addWidget(pick, 0, Qt::AlignLeft);
	const auto blur = settingCheck(box, u"backgroundBlur"_q, QObject::tr("Blur the photo"), blurred());
	blur->setVisible(before == kPhoto);
	QObject::connect(own, &QAbstractButton::toggled, blur, &QWidget::setVisible);
	const auto failed = label({}, u"warning"_q, true);
	failed->hide();
	box->addWidget(failed);
	box->addWidget(label(QObject::tr("Used in all your chats. Only you see it."), u"meta"_q, true));
	const auto fresh = std::make_shared<QImage>();
	const auto look = [=] {
		const auto &photo = fresh->isNull() ? ChatBackground::photo() : *fresh;
		own->setPhoto(blur->isChecked() ? soft(photo) : photo);
	};
	QObject::connect(blur, &QCheckBox::toggled, window, look);
	QObject::connect(pick, &QPushButton::clicked, window, [=] {
		const auto guard = QPointer<QDialog>(window);
		const auto path = QFileDialog::getOpenFileName(window, QObject::tr("Choose photo"), {},
			QObject::tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.webp)"_q);
		if (!guard || path.isEmpty()) return;
		const auto image = ChatPreview::chosen(path, kLongest);
		failed->setText(QObject::tr("Couldn’t open this picture. Choose another one."));
		failed->setVisible(image.isNull());
		if (image.isNull()) return;
		*fresh = image;
		look();
		own->show();
		own->setChecked(true);
		own->setFocus();
		pick->setText(another());
	});
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto cancel = button(QObject::tr("Cancel"), u"cancelBackground"_q);
	QObject::connect(cancel, &QPushButton::clicked, window, &QDialog::reject);
	actions->addWidget(cancel);
	const auto save = button(QObject::tr("Save"), u"saveBackground"_q, u"primary"_q);
	save->setDefault(true);
	actions->addWidget(save);
	box->addLayout(actions);
	QObject::connect(save, &QPushButton::clicked, window, [=] {
		const auto now = group->checkedButton() ? group->checkedButton()->property("tone").toString() : before;
		const auto other = now == kPhoto ? !fresh->isNull() : now != before;
		const auto softer = now == kPhoto && blur->isChecked() != blurred();
		if (!other && !softer) return window->accept();
		if (now != kPhoto) {
			setTone(now);
		} else if (other && !setPhoto(*fresh)) {
			failed->setText(QObject::tr("Couldn’t save this photo. Check whether there’s enough space, then try again."));
			failed->show();
			return;
		}
		if (softer) QSettings().setValue(kBlur, blur->isChecked());
		changed();
		window->accept();
	});
	// Or the first one is outlined too, as if it were chosen.
	if (const auto now = group->checkedButton()) now->setFocus();
	window->open();
}

}
