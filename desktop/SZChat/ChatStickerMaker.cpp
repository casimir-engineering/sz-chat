#include "ChatMovingPicture.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QBuffer>
#include <QtCore/QFile>
#include <QtCore/QStandardPaths>
#include <QtCore/QThreadPool>
#include <QtGui/QColorSpace>
#include <QtGui/QMouseEvent>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QApplication>
#include <QtWidgets/QButtonGroup>
#include <QtWidgets/QDialog>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QProgressBar>

#include <atomic>
#include <new>

using namespace ChatUi;

namespace {

constexpr auto kLargest = 2'000'000; // The library takes none that is larger, in bytes.
constexpr auto kSource = qint64(64) * 1024 * 1024;
constexpr auto kSeen = 2048; // Of a photo while it is cut.
constexpr auto kMoment = 400;

// What was found in a file.
struct Found {
	enum class Kind { Gone, Unfit, Same, Made, Cut } kind = Kind::Gone;
	QByteArray made;
	QString ending;
	QImage photo;
};

Found look(const QString &path, bool checked, const std::function<bool()> &going) {
	using Kind = Found::Kind;
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly)) return {};
	if (file.size() <= 0 || file.size() > kSource) return { Kind::Unfit };
	const auto bytes = file.readAll();
	const auto facts = ChatMoving::facts(bytes);
	const auto &size = facts.size;
	if (facts.count > 1) {
		// Nobody shows that a PNG moves.
		if (facts.form != "png" && bytes.size() <= kLargest && size.width() <= 8192 && size.height() <= 8192) {
			const auto plain = ChatMoving::withoutNotes(bytes);
			return plain.isEmpty() ? Found{ Kind::Same } : Found{ Kind::Made, plain, u"webp"_q };
		}
		const auto by = ChatMoving::writer();
		const auto made = ChatMoving::smaller(bytes, kLargest, going, by);
		if (made.isEmpty()) return { Kind::Unfit };
		return { Kind::Made, made, QString::fromLatin1(by.form) };
	}
	const auto photo = ChatPreview::chosen(path, kSeen, checked);
	if (photo.isNull()) return { Kind::Unfit };
	return { Kind::Cut, {}, {}, photo };
}

// Always a new picture, with nothing of the photo’s own notes, such as where it was taken.
Found still(const QImage &part) {
	auto small = part;
	if (std::max(small.width(), small.height()) > ChatMoving::kLongestSide) {
		small = small.scaled(small.size().scaled(ChatMoving::kLongestSide, ChatMoving::kLongestSide, Qt::KeepAspectRatio).expandedTo({ 1, 1 }),
			Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
	}
	// A phone’s photo has more colors than the usual ones, and would become pale.
	if (small.colorSpace().isValid() && small.colorSpace() != QColorSpace(QColorSpace::SRgb)) small.convertToColorSpace(QColorSpace::SRgb);
	auto fresh = QImage(small.size(), QImage::Format_ARGB32_Premultiplied);
	fresh.fill(Qt::transparent);
	QPainter(&fresh).drawImage(0, 0, small);
	auto clear = false;
	for (auto y = 0; y < fresh.height() && !clear; ++y) {
		const auto line = reinterpret_cast<const QRgb*>(fresh.constScanLine(y));
		clear = std::any_of(line, line + fresh.width(), [](QRgb one) { return qAlpha(one) != 255; });
	}
	if (!clear) fresh = fresh.convertToFormat(QImage::Format_RGB32);
	auto result = Found{ Found::Kind::Unfit };
	if (const auto by = ChatMoving::writer(); by.form == "webp") {
		result.made = by.still(fresh, 90);
		result.ending = u"webp"_q;
	} else {
		auto buffer = QBuffer(&result.made);
		buffer.open(QIODevice::WriteOnly);
		fresh.save(&buffer, clear ? "PNG" : "JPG", clear ? -1 : 90);
		result.ending = clear ? u"png"_q : u"jpg"_q;
	}
	if (!result.made.isEmpty() && result.made.size() <= kLargest) result.kind = Found::Kind::Made;
	return result;
}

// The files come from strangers. One that takes too much memory is one that doesn’t fit.
Found careful(const std::function<Found()> &make) {
	try {
		return make();
	} catch (const std::bad_alloc &) {
		return { Found::Kind::Unfit };
	}
}

QString workshop() {
	return QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + u"/New stickers"_q;
}

// The photo, and the part of it that stays: drawn and pulled as in Telegram’s editor.
class CutView final : public QWidget, public ChatHide::Personal {
public:
	explicit CutView(QImage photo) : _photo(std::move(photo)), _part(_photo.rect()) {
		setObjectName(u"stickerCut"_q);
		setAccessibleName(QObject::tr("Photo"));
		setMouseTracking(true);
		setMinimumSize(420, 320);
	}

	QRegion personal() const override {
		return rect();
	}
	[[nodiscard]] QImage result() const {
		return _photo.copy(_part.toRect() & _photo.rect());
	}
	void setSquare(bool square) {
		_square = square;
		if (square) {
			const auto side = std::min(_part.width(), _part.height());
			auto next = QRectF(0, 0, side, side);
			next.moveCenter(_part.center());
			_part = next;
		}
		update();
	}
	void turnLeft() {
		const auto width = double(_photo.width());
		_part = QRectF(_part.y(), width - _part.x() - _part.width(), _part.height(), _part.width());
		_photo = _photo.transformed(QTransform().rotate(-90));
		update();
	}
	void mirror() {
		_part.moveLeft(_photo.width() - _part.x() - _part.width());
		_photo = _photo.transformed(QTransform().scale(-1, 1));
		update();
	}

private:
	static constexpr auto kReach = 10; // How far beside a line the pointer still takes it.
	static constexpr auto kLeast = 24.; // As seen here, so that it can still be taken.

	[[nodiscard]] QRectF place() const {
		const auto room = QRectF(rect()).adjusted(kReach, kReach, -kReach, -kReach);
		const auto full = QSizeF(_photo.size()) / devicePixelRatioF();
		// A small one is shown larger, to be cut well.
		auto size = QSizeF(_photo.size()).scaled(room.size(), Qt::KeepAspectRatio);
		if (size.width() > full.width() * 4) size = full * 4;
		auto result = QRectF(QPointF(), size);
		result.moveCenter(room.center());
		return result;
	}
	[[nodiscard]] double scale() const {
		return place().width() / _photo.width();
	}
	[[nodiscard]] QRectF seen() const {
		const auto by = scale();
		return QRectF(place().topLeft() + _part.topLeft() * by, _part.size() * by);
	}
	[[nodiscard]] Qt::Edges edgesAt(QPointF at, bool *inside) const {
		const auto area = seen();
		*inside = area.contains(at);
		if (!area.adjusted(-kReach, -kReach, kReach, kReach).contains(at)) return {};
		const auto close = [](double a, double b) { return std::abs(a - b) <= kReach; };
		auto result = Qt::Edges();
		if (close(at.x(), area.left())) result |= Qt::LeftEdge;
		else if (close(at.x(), area.right())) result |= Qt::RightEdge;
		if (close(at.y(), area.top())) result |= Qt::TopEdge;
		else if (close(at.y(), area.bottom())) result |= Qt::BottomEdge;
		// A square is pulled at its corners.
		const auto corner = (result & (Qt::LeftEdge | Qt::RightEdge)) && (result & (Qt::TopEdge | Qt::BottomEdge));
		return _square && !corner ? Qt::Edges() : result;
	}
	void showCursor(Qt::Edges edges, bool inside) {
		const auto across = bool(edges & (Qt::LeftEdge | Qt::RightEdge));
		const auto along = bool(edges & (Qt::TopEdge | Qt::BottomEdge));
		const auto down = edges == (Qt::LeftEdge | Qt::TopEdge) || edges == (Qt::RightEdge | Qt::BottomEdge);
		setCursor(across && along ? (down ? Qt::SizeFDiagCursor : Qt::SizeBDiagCursor) : across ? Qt::SizeHorCursor
			: along ? Qt::SizeVerCursor : inside ? Qt::SizeAllCursor : Qt::ArrowCursor);
	}

	void mousePressEvent(QMouseEvent *event) override {
		if (event->button() != Qt::LeftButton) return;
		auto inside = false;
		_edges = edgesAt(event->position(), &inside);
		_held = _edges || inside;
		_from = event->position();
		_before = _part;
		update();
	}
	void mouseMoveEvent(QMouseEvent *event) override {
		if (!_held) {
			auto inside = false;
			const auto edges = edgesAt(event->position(), &inside);
			return showCursor(edges, inside);
		}
		const auto by = (event->position() - _from) / scale();
		const auto whole = QRectF(_photo.rect());
		if (!_edges) {
			_part = _before.translated(std::clamp(by.x(), -_before.left(), whole.right() - _before.right()),
				std::clamp(by.y(), -_before.top(), whole.bottom() - _before.bottom()));
			return update();
		}
		const auto least = kLeast / scale();
		const auto wide = std::min(least, _before.width()), high = std::min(least, _before.height());
		auto next = _before;
		if (_square) {
			const auto left = bool(_edges & Qt::LeftEdge), top = bool(_edges & Qt::TopEdge);
			const auto room = std::min(left ? _before.right() : whole.right() - _before.left(), top ? _before.bottom() : whole.bottom() - _before.top());
			const auto more = std::max(left ? -by.x() : by.x(), top ? -by.y() : by.y());
			const auto side = std::clamp(_before.width() + more, wide, room);
			if (left) next.setLeft(_before.right() - side);
			else next.setRight(_before.left() + side);
			if (top) next.setTop(_before.bottom() - side);
			else next.setBottom(_before.top() + side);
		} else {
			if (_edges & Qt::LeftEdge) next.setLeft(std::clamp(_before.left() + by.x(), 0., _before.right() - wide));
			if (_edges & Qt::RightEdge) next.setRight(std::clamp(_before.right() + by.x(), _before.left() + wide, whole.right()));
			if (_edges & Qt::TopEdge) next.setTop(std::clamp(_before.top() + by.y(), 0., _before.bottom() - high));
			if (_edges & Qt::BottomEdge) next.setBottom(std::clamp(_before.bottom() + by.y(), _before.top() + high, whole.bottom()));
		}
		_part = next;
		update();
	}
	void mouseReleaseEvent(QMouseEvent *) override {
		_held = false;
		update();
	}

	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
		p.fillRect(rect(), QColor(0x10, 0x14, 0x19));
		const auto whole = place(), area = seen();
		// Dark parts of a transparent picture would vanish on the dark ground.
		if (_photo.hasAlphaChannel()) p.fillRect(whole, QColor(0x8A, 0x8F, 0x94));
		p.drawImage(whole, _photo);
		auto beside = QPainterPath(), kept = QPainterPath();
		beside.addRect(whole);
		kept.addRect(area);
		p.fillPath(beside.subtracted(kept), QColor(0, 0, 0, 140));
		p.setBrush(Qt::NoBrush);
		if (_held) {
			p.setPen(QPen(QColor(255, 255, 255, 130), 1));
			for (auto i = 1; i < 3; ++i) {
				const auto x = area.left() + area.width() * i / 3, y = area.top() + area.height() * i / 3;
				p.drawLine(QPointF(x, area.top()), QPointF(x, area.bottom()));
				p.drawLine(QPointF(area.left(), y), QPointF(area.right(), y));
			}
		}
		p.setPen(QPen(QColor(255, 255, 255, 200), 1));
		p.drawRect(area);
		p.setPen(QPen(Qt::white, 4, Qt::SolidLine, Qt::SquareCap));
		const auto arm = std::min(16., std::min(area.width(), area.height()) / 2);
		for (const auto &[corner, x, y] : { std::tuple(area.topLeft(), 1, 1), std::tuple(area.topRight(), -1, 1),
			std::tuple(area.bottomLeft(), 1, -1), std::tuple(area.bottomRight(), -1, -1) }) {
			p.drawLine(corner, corner + QPointF(arm * x, 0));
			p.drawLine(corner, corner + QPointF(0, arm * y));
		}
	}

	QImage _photo;
	QRectF _part, _before; // In its own pixels.
	QPointF _from;
	Qt::Edges _edges;
	bool _square = false, _held = false;

};

// One after the other, in the order they were chosen.
struct Making {
	QStringList files;
	int at = 0, added = 0, unfit = 0;
	bool chosen = false; // Else it is the picture of a message.
	bool asking = false; // The library has it now.
	QString problem; // What ended it.
	QPointer<QDialog> over; // The photo on the whole screen that it is made from.
	QPointer<QDialog> page; // Where a photo is cut.
	QPointer<QDialog> sign; // That it takes a while.
	std::atomic<bool> stopped = false;
	QMetaObject::Connection quitting;
};

QString summary(const Making &work) {
	auto result = QString();
	if (work.added) result = work.added == 1 ? QObject::tr("Added to your stickers") : QObject::tr("%1 stickers added").arg(work.added);
	const auto bad = work.unfit == 1 ? QObject::tr("1 picture can’t be made into a sticker.")
		: QObject::tr("%1 pictures can’t be made into stickers.").arg(work.unfit);
	const auto more = [&](const QString &words) { result += (result.isEmpty() ? QString() : u". "_q) + words; };
	if (work.unfit) more(work.files.size() == 1 ? QObject::tr("This picture can’t be made into a sticker.") : bad);
	if (!work.problem.isEmpty()) result = result.isEmpty() ? work.problem : result + (work.unfit ? u" "_q : u". "_q) + work.problem;
	return result;
}

}

// What the system left when it ended the app in the middle, too.
void ChatWindow::State::forgetMade() {
	QDir(workshop()).removeRecursively();
}

QString ChatWindow::State::ownSticker(const QJsonObject &item) const {
	auto key = str(item, "sticker_id");
	if (key.isEmpty()) key = stickers.same.value(filePath(item));
	if (key.isEmpty()) return {};
	if (!stickers.known) return flag(item, "my_sticker") ? key : QString();
	const auto among = std::any_of(stickers.list.begin(), stickers.list.end(), [&](const QJsonValue &one) { return one[u"id"].toString() == key; });
	return among ? key : QString();
}

void ChatWindow::State::chooseStickers() {
	const auto files = QFileDialog::getOpenFileNames(w, tr("Choose pictures"), {},
		tr("Pictures") + u" (*.png *.jpg *.jpeg *.heic *.heif *.webp *.gif)"_q);
	if (!files.isEmpty()) makeStickers(files, nullptr, true);
}

void ChatWindow::State::makeStickers(const QStringList &files, QDialog *over, bool chosen) {
	if (files.isEmpty() || !stickers.makes || stickers.stop) return;
	const auto failed = tr("Couldn’t add the sticker. Try again.");
	if (!online) return over ? ChatPreview::say(over, failed) : notify(failed);
	const auto work = std::make_shared<Making>();
	work->files = files;
	work->chosen = chosen;
	work->over = over;
	const auto parent = [=, this]() -> QWidget* { return work->over ? static_cast<QWidget*>(work->over) : w; };
	const auto chat = chatToken;
	const auto finish = [=, this] {
		if (!stickers.stop) return;
		stickers.stop = nullptr;
		work->stopped = true;
		disconnect(work->quitting);
		if (!work->asking) forgetMade();
		for (const auto &one : { work->page, work->sign }) if (one) one->close();
		const auto words = summary(*work);
		if (work->over) ChatPreview::say(work->over, words);
		else if (!words.isEmpty()) notify(words);
		// Whoever came from the panel sees the new ones there.
		if (!chosen || !work->added) return;
		QTimer::singleShot(0, this, [=, this] {
			if (chat == chatToken && QApplication::applicationState() == Qt::ApplicationActive && !QApplication::activeModalWidget()) showStickers();
		});
	};
	const auto next = std::make_shared<std::function<void()>>();
	const auto end = [=](const QString &problem) {
		work->problem = problem;
		finish();
		// Not from within itself.
		QTimer::singleShot(0, qApp, [=] { *next = nullptr; });
	};
	// Without the library a photo can still be cut. Only what it was asked for gets no answer.
	stickers.stop = [=, this](bool otherAccount) {
		if (otherAccount || work->asking) QTimer::singleShot(0, this, [=] { if (!work->stopped) end(failed); });
	};
	// The app waits at its end for whatever still runs beside it.
	work->quitting = connect(qApp, &QCoreApplication::aboutToQuit, this, [=] { work->stopped = true; });
	if (over) connect(over, &QObject::destroyed, this, [=, this] {
		if (work->stopped || (!work->page && !work->sign)) return;
		work->stopped = true;
		disconnect(work->quitting);
		stickers.stop = nullptr;
		QTimer::singleShot(0, qApp, [=] { *next = nullptr; });
	});
	const auto stopAt = [=] {
		if (work->stopped) return;
		work->stopped = true;
		end({});
	};
	// Nothing is on the screen while something is read or made. After a moment that says so.
	const auto wait = [=, this, turn = std::make_shared<int>(0)](bool on) {
		const auto mine = ++*turn;
		if (!on) {
			if (work->sign) work->sign->accept();
			return;
		}
		QTimer::singleShot(kMoment, this, [=, this] {
			if (mine != *turn || work->stopped || work->sign) return;
			const auto sign = new QDialog(parent());
			work->sign = sign;
			sign->setObjectName(u"makingSticker"_q);
			sign->setAttribute(Qt::WA_DeleteOnClose);
			sign->setWindowModality(Qt::WindowModal);
			sign->setWindowTitle(tr("New sticker"));
			if (work->over) applyTheme(sign, palette);
			const auto box = new QVBoxLayout(sign);
			box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
			box->setSpacing(st::inset);
			box->addWidget(label(tr("Making the sticker…")));
			const auto bar = new QProgressBar();
			bar->setRange(0, 0);
			bar->setTextVisible(false);
			box->addWidget(bar);
			const auto cancel = button(tr("Cancel"), u"cancelMaking"_q);
			connect(cancel, &QPushButton::clicked, sign, &QDialog::reject);
			box->addWidget(cancel, 0, Qt::AlignRight);
			connect(sign, &QDialog::rejected, this, stopAt);
			sign->open();
		});
	};
	const auto keep = [=, this](const QString &path, bool same) {
		if (!online) {
			wait(false);
			return end(failed);
		}
		work->asking = true;
		askQuietly(u"sticker_add"_q, {{ u"path"_q, path }, { u"index"_q, work->added }}, [=, this](bool ok, QJsonObject answer) {
			work->asking = false;
			if (path != work->files.value(work->at)) QFile::remove(path);
			if (work->stopped) {
				if (ok) takeStickers(answer);
				return;
			}
			const auto code = str(answer, "code");
			if (ok) {
				++work->added;
				if (same && !chosen) stickers.same.insert(path, str(answer, "added"));
				takeStickers(answer);
			} else if (code == u"invalid_field") {
				++work->unfit;
			} else {
				wait(false);
				return end(code == u"limit" && !str(answer, "message").isEmpty() ? str(answer, "message")
					: code == u"disk_full" ? tr("There isn’t enough space on this Mac.") : failed);
			}
			++work->at;
			(*next)();
		});
	};
	const auto take = [=, this](const Found &found) {
		if (found.kind == Found::Kind::Same) return keep(work->files[work->at], true);
		if (found.kind == Found::Kind::Made) {
			QDir().mkpath(workshop());
			auto file = QFile(workshop() + u"/%1.%2"_q.arg(token(), found.ending));
			if (file.open(QIODevice::WriteOnly) && file.write(found.made) == found.made.size() && file.flush()) {
				file.close();
				return keep(QFileInfo(file).absoluteFilePath(), false);
			}
			wait(false);
			return end(tr("There isn’t enough space on this Mac."));
		}
		if (found.kind == Found::Kind::Gone && work->files.size() == 1) {
			wait(false);
			return end(tr("This file is no longer on this Mac."));
		}
		++work->unfit;
		++work->at;
		(*next)();
	};
	// Runs beside the app, and gives back only if somebody still waits for it.
	const auto beside = [=, this](std::function<Found()> make, std::function<void(const Found &)> then) {
		wait(true);
		QThreadPool::globalInstance()->start([=, guard = QPointer<QObject>(this)] {
			const auto found = careful(make);
			QMetaObject::invokeMethod(qApp, [=] { if (guard && !work->stopped) then(found); }, Qt::QueuedConnection);
		});
	};
	const auto cut = [=, this](const QImage &photo) {
		wait(false);
		const auto several = work->files.size() > 1;
		const auto popup = new QDialog(parent());
		work->page = popup;
		popup->setObjectName(u"newStickerDialog"_q);
		popup->setAttribute(Qt::WA_DeleteOnClose);
		popup->setWindowModality(Qt::WindowModal);
		popup->setWindowTitle(several ? tr("New sticker, %1 of %2").arg(work->at + 1).arg(work->files.size()) : tr("New sticker"));
		// Over the photo on the whole screen it would have that one’s dark colors, with nothing of ours.
		if (work->over) applyTheme(popup, palette);
		const auto box = new QVBoxLayout(popup);
		box->setContentsMargins(0, 0, 0, st::inset);
		box->setSpacing(st::inset);
		const auto view = new CutView(photo);
		box->addWidget(view, 1);
		const auto line = new QHBoxLayout();
		line->setContentsMargins(st::margin, 0, st::margin, 0);
		line->setSpacing(st::gap);
		const auto shapes = new QButtonGroup(popup);
		for (const auto &[words, name, square] : { std::tuple(tr("Free"), u"cutFree"_q, false), std::tuple(tr("Square"), u"cutSquare"_q, true) }) {
			const auto one = button(words, name);
			one->setProperty("choice", true);
			one->setCheckable(true);
			one->setChecked(!square);
			one->setAutoDefault(false);
			shapes->addButton(one);
			connect(one, &QPushButton::clicked, view, [=, square = square] { view->setSquare(square); });
			line->addWidget(one);
		}
		const auto turn = iconButton(u"cutTurn"_q, tr("Turn left"), u"turnLeft"_q);
		connect(turn, &QPushButton::clicked, view, [=] { view->turnLeft(); });
		const auto flip = iconButton(u"cutMirror"_q, tr("Mirror"), u"mirror"_q);
		connect(flip, &QPushButton::clicked, view, [=] { view->mirror(); });
		for (const auto one : { turn, flip }) {
			one->setAutoDefault(false);
			line->addWidget(one);
		}
		line->addStretch();
		const auto leave = button(several ? tr("Skip") : tr("Cancel"), u"cancelCut"_q);
		leave->setAutoDefault(false);
		line->addWidget(leave);
		const auto add = button(tr("Add"), u"addCut"_q, u"primary"_q);
		add->setDefault(true);
		line->addWidget(add);
		box->addLayout(line);
		const auto skipped = std::make_shared<bool>(false);
		connect(leave, &QPushButton::clicked, popup, [=] {
			*skipped = several;
			popup->reject();
		});
		connect(add, &QPushButton::clicked, popup, &QDialog::accept);
		connect(popup, &QDialog::finished, this, [=](int result) {
			if (work->stopped) return;
			if (result == QDialog::Accepted) {
				return beside([part = view->result()] { return still(part); }, take);
			}
			if (!*skipped) return stopAt();
			++work->at;
			(*next)();
		});
		refreshIcons(popup, palette);
		popup->resize(560, 520);
		popup->open();
		add->setFocus();
	};
	*next = [=] {
		if (work->stopped) return;
		if (work->at >= work->files.size()) {
			wait(false);
			return end({});
		}
		const auto path = work->files[work->at];
		beside([=] { return look(path, !chosen, [=] { return !work->stopped; }); }, [=](const Found &found) {
			if (found.kind == Found::Kind::Cut) cut(found.photo);
			else take(found);
		});
	};
	(*next)();
}
