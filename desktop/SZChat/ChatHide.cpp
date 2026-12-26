#include "ChatHide.h"
#include "ChatStyle.h"

#include <QtCore/QMutex>
#include <QtCore/QRegularExpression>
#include <QtCore/QScopedValueRollback>
#include <QtCore/QSet>
#include <QtCore/QTranslator>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QDialog>
#include <QtWidgets/QDialogButtonBox>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QMainWindow>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMessageBox>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QProgressBar>
#include <QtWidgets/QRadioButton>
#include <QtWidgets/QScrollArea>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QSpinBox>
#include <QtWidgets/QSplitter>
#include <QtWidgets/QStackedWidget>
#include <QtWidgets/QWidgetAction>

#include <typeinfo>

namespace ChatHide {

namespace {

bool Taking = false;

// Never translates. It notes which texts are the app’s own.
class Notes final : public QTranslator {
public:
	using QTranslator::QTranslator;

	QString translate(const char *, const char *source, const char *, int) const override {
		const auto text = QString::fromUtf8(source);
		const auto lock = QMutexLocker(&_mutex);
		if (_texts.contains(text)) return {};
		_texts.insert(text);
		static const auto place = QRegularExpression(u"%(?:n|[1-9])"_q);
		if (!text.contains(place)) return {};
		// “%1 members” is the app’s own with a count in it. With a name in it, it isn’t.
		static const auto word = QRegularExpression(u"\\p{L}{3}"_q);
		if (!QString(text).remove(place).contains(word)) return {};
		auto pattern = QRegularExpression::escape(text);
		pattern.replace(QRegularExpression(u"\\\\%(?:n|[1-9])"_q), u"[0-9]{1,6}"_q);
		_counted.append(QRegularExpression(QRegularExpression::anchoredPattern(pattern)));
		return {};
	}

	bool has(const QString &text) const {
		const auto lock = QMutexLocker(&_mutex);
		if (_texts.contains(text)) return true;
		return std::any_of(_counted.cbegin(), _counted.cend(),
			[&](const QRegularExpression &counted) { return counted.match(text).hasMatch(); });
	}

private:
	mutable QMutex _mutex;
	mutable QSet<QString> _texts;
	mutable QList<QRegularExpression> _counted;

};

Notes *Known = nullptr;

QRect lines(const QLabel *view) {
	const auto kind = view->property("kind").toString();
	if (view->textFormat() != Qt::PlainText || kind == u"day" || kind == u"dropArea") return view->rect();
	const auto area = view->contentsRect();
	const auto text = view->fontMetrics().boundingRect(area,
		int(view->alignment()) | (view->wordWrap() ? int(Qt::TextWordWrap) : 0), view->text());
	return text.adjusted(-st::gap, -st::unit, st::gap, st::unit) & view->rect();
}

void collect(const QWidget *view, const QWidget *root, QRegion clip, QRegion &covers) {
	if (!view->isVisible()) return;
	const auto area = QRect(view->mapTo(root, QPoint()), view->size());
	clip &= area;
	if (clip.isEmpty()) return;
	const auto cover = [&](const QRegion &part) { covers += part.translated(area.topLeft()) & clip; };
	const auto inside = view->rect().adjusted(st::unit, st::unit, -st::unit, -st::unit);
	const auto &type = typeid(*view);
	const auto marked = view->property("personal").toBool();
	const auto plain = view->property("plain").toBool();
	if (const auto painted = dynamic_cast<const Personal*>(view)) {
		cover(painted->personal());
	} else if (const auto field = qobject_cast<const QLineEdit*>(view)) {
		if (!field->text().isEmpty() || !own(field->placeholderText())) cover(inside);
		return;
	} else if (const auto field = qobject_cast<const QPlainTextEdit*>(view)) {
		if (!field->document()->isEmpty() || !own(field->placeholderText())) cover(inside);
		return;
	} else if (const auto menu = qobject_cast<const QMenu*>(view)) {
		for (const auto action : menu->actions()) {
			if (!action->isSeparator() && action->isVisible() && (!own(action->text()) || !action->icon().isNull())) {
				// Words of our own in a menu reach its upper edge.
				const auto air = qobject_cast<const QWidgetAction*>(action) ? 0 : st::unit;
				cover(menu->actionGeometry(action).adjusted(st::gap, air, -st::gap, -air));
			}
		}
		return;
	} else if (const auto choice = qobject_cast<const QComboBox*>(view)) {
		if (marked || !own(choice->currentText())) cover(inside.adjusted(0, 0, -st::margin, 0));
		return;
	} else if (const auto list = qobject_cast<const QListWidget*>(view)) {
		// The boxes in front stay. Every name after them goes.
		clip &= QRect(list->viewport()->mapTo(root, QPoint()), list->viewport()->size());
		const auto offset = list->viewport()->pos();
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			if (item->isHidden()) continue;
			const auto left = item->data(Qt::CheckStateRole).isValid() ? st::inset + st::radius - st::line : 0;
			cover(list->visualItemRect(item).adjusted(left, st::unit, -st::unit, -st::unit).translated(offset));
		}
		return;
	} else if (type == typeid(QScrollArea)) {
		const auto area = static_cast<const QScrollArea*>(view);
		clip &= QRect(area->viewport()->mapTo(root, QPoint()), area->viewport()->size());
		if (area->widget()) collect(area->widget(), root, clip, covers);
		return;
	} else if (type == typeid(QSpinBox) || type == typeid(QScrollBar) || type == typeid(QProgressBar)) {
		return;
	} else if (type == typeid(QLabel) || view->property("kind").toString() == u"day") {
		const auto label = static_cast<const QLabel*>(view);
		if (!label->pixmap().isNull() || label->movie()) {
			if (!plain) cover(view->rect());
		} else if (marked || !own(label->text())) {
			cover(lines(label));
		}
		return;
	} else if (type == typeid(QPushButton) || type == typeid(QCheckBox) || type == typeid(QRadioButton)
			|| (plain && qobject_cast<const QAbstractButton*>(view))) {
		const auto button = static_cast<const QAbstractButton*>(view);
		const auto picture = !button->icon().isNull() && !plain && !button->property("symbol").isValid();
		if (marked || picture || !own(button->text())) {
			const auto spare = qMax(0, view->width() - view->sizeHint().width()) / 2;
			cover(type == typeid(QPushButton) ? view->rect().adjusted(spare, 0, -spare, 0) : inside);
		}
	} else if (marked || (!plain && type != typeid(QWidget) && type != typeid(QFrame)
			&& type != typeid(QDialog) && type != typeid(QStackedWidget) && type != typeid(QSplitter)
			&& type != typeid(QSplitterHandle) && type != typeid(QDialogButtonBox)
			&& type != typeid(QMessageBox))) {
		cover(view->rect());
		return;
	}
	for (const auto child : view->children()) {
		const auto next = qobject_cast<const QWidget*>(child);
		if (next && !next->isWindow()) collect(next, root, clip, covers);
	}
}

}

void install() {
	if (Known) return;
	Known = new Notes(qApp);
	// What Friends says about a message, which comes from the helper, and the parts of a call’s route.
	for (const auto word : { "Delivered", "Sent", "Sending", "Sending…", "Queued", "Failed", "Read",
		"Received", "Waiting…", "Not sent", "Encrypted", "Direct" }) Known->translate(nullptr, word, nullptr, -1);
	QCoreApplication::installTranslator(Known);
}

bool own(const QString &text) {
	const auto value = text.trimmed();
	if (value.isEmpty()) return true;
	if (!Known) return false;
	static const auto word = QRegularExpression(u"[\\p{L}\\p{N}]"_q);
	if (!value.contains(word) && value.size() < 3) return true;
	static const auto moment = QRegularExpression(
		u"^(?:(?:Today|Yesterday|(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)[a-z]*|(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]* \\d{1,2}(?:, \\d{4})?)(?:,? (?:· )?\\d{1,2}:\\d{2})?|\\d{1,2}:\\d{2})\\z"_q);
	if (moment.match(value).hasMatch() || Known->has(value)) return true;
	// “Nearby · 3”, “14:20 · Sent”.
	static const auto gap = QRegularExpression(u" · |\\n|   | \\("_q);
	static const auto count = QRegularExpression(u"^\\d{1,3}\\+?\\)?\\z"_q);
	const auto parts = value.split(gap);
	auto words = false;
	for (const auto &part : parts) {
		const auto known = Known->has(part) || moment.match(part).hasMatch();
		if (!known && !count.match(part).hasMatch()) return false;
		words |= known;
	}
	return words && parts.size() > 1;
}

bool taking() {
	return Taking;
}

Picture take(QWidget *window) {
	const auto making = QScopedValueRollback(Taking, true);
	struct Layer {
		QWidget *view = nullptr;
		QPoint place;
		int depth = 0;
	};
	auto layers = QList<Layer>{ { window, {} } };
	auto area = window->rect();
	const auto origin = window->mapToGlobal(QPoint());
	for (const auto top : QApplication::topLevelWidgets()) {
		if (!top->isVisible() || (!qobject_cast<QDialog*>(top) && top->windowType() != Qt::Popup)) continue;
		auto parent = top->parentWidget();
		auto depth = 1;
		while (parent && parent != window) {
			depth += parent->isWindow() ? 1 : 0;
			parent = parent->parentWidget();
		}
		if (!parent) continue;
		const auto place = top->mapToGlobal(QPoint()) - origin;
		// A menu is in front of everything.
		layers.append({ top, place, depth + (top->windowType() == Qt::Popup ? 100 : 0) });
		area |= QRect(place, top->size());
	}
	std::stable_sort(layers.begin(), layers.end(), [](const Layer &a, const Layer &b) { return a.depth < b.depth; });
	const auto ratio = window->devicePixelRatioF();
	auto result = Picture();
	for (const auto image : { &result.open, &result.hidden }) {
		*image = QImage(area.size() * ratio, QImage::Format_RGB32);
		image->setDevicePixelRatio(ratio);
		image->fill(QColor(0x808890));
	}
	auto open = QPainter(&result.open);
	auto hidden = QPainter(&result.hidden);
	const auto dark = QColor(window->property("surface").toString()).lightness() < 128;
	for (const auto &layer : layers) {
		// Grabbing paints every view first, so what they say they painted is what is in the picture.
		const auto picture = layer.view->grab();
		auto covers = QRegion();
		collect(layer.view, layer.view, layer.view->rect(), covers);
		const auto place = layer.place - area.topLeft();
		open.drawPixmap(place, picture);
		hidden.drawPixmap(place, picture);
		for (const auto &part : covers.translated(place)) {
			hidden.fillRect(part, QColor(dark ? 0x5D7285 : 0x2B333B));
		}
	}
	return result;
}

}
