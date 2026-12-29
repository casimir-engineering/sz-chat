#include "ChatStyle.h"

#include <QtCore/QCache>
#include <QtCore/QTextBoundaryFinder>
#include <QtGui/QGlyphRun>
#include <QtGui/QTextLayout>
#include <QtWidgets/QApplication>

#include <algorithm>

namespace {

// Signs that can be missing in this computer’s fonts: symbols, emoji and what only some makers’ own fonts have.
bool doubtful(QChar c) {
	return (c >= QChar(0x2190) && c <= QChar(0x2BFF)) || (c >= QChar(0xD800) && c <= QChar(0xF8FF));
}

bool drawn(const QString &sign) {
	auto layout = QTextLayout(sign, QApplication::font());
	layout.beginLayout();
	layout.createLine();
	layout.endLayout();
	const auto runs = layout.glyphRuns();
	for (const auto &run : runs) {
		if (run.glyphIndexes().contains(0)) return false;
	}
	return !runs.isEmpty();
}

bool joins(char32_t sign) {
	return sign == 0x200D || sign == 0xFE0E || sign == 0xFE0F;
}

bool missing(char32_t sign) {
	if (joins(sign) || (sign >= 0x20000 && sign <= 0x3FFFF)) return false;
	const auto kind = QChar::category(sign);
#if defined(Q_OS_WIN) || defined(Q_OS_LINUX)
	// Windows does find something for these, but in a font that means something else by them.
	if (kind == QChar::Other_PrivateUse) return true;
#else
	// Some font has something for most of these, but it means nothing here. After them comes the Apple sign.
	if (sign >= 0xE000 && sign < 0xF8FF) return true;
#endif
	return (kind == QChar::Other_PrivateUse || kind == QChar::Other_NotAssigned || kind == QChar::Symbol_Other || kind == QChar::Symbol_Modifier)
		&& !drawn(QString::fromUcs4(&sign, 1));
}

QString without(const QString &text) {
	auto kept = QString();
	auto gone = false;
	auto dropped = false;
	auto signs = QTextBoundaryFinder(QTextBoundaryFinder::Grapheme, text);
	auto from = qsizetype(0);
	for (auto to = signs.toNextBoundary(); to >= 0; from = to, to = signs.toNextBoundary()) {
		const auto sign = text.mid(from, to - from);
		const auto parts = std::any_of(sign.begin(), sign.end(), doubtful) ? sign.toUcs4() : QList<uint>();
		if (std::none_of(parts.begin(), parts.end(), missing)) {
			// One space where a sign stood between two.
			if (dropped && sign == u" " && (kept.isEmpty() || kept.back().isSpace())) continue;
			dropped = false;
			kept += sign;
			continue;
		}
		gone = dropped = true;
		// Joined of several: without its first part the rest, such as a skin tone, means nothing.
		if (missing(parts.first())) continue;
		for (const auto part : parts) {
			const auto one = char32_t(part);
			if (!joins(one) && !missing(one)) kept += QString::fromUcs4(&one, 1);
		}
	}
	kept = kept.trimmed();
	return !gone || kept.isEmpty() ? text : kept;
}

}

QString ChatUi::legible(const QString &text) {
	if (std::none_of(text.begin(), text.end(), doubtful)) return text;
	static auto known = QCache<QString, QString>(1000);
	if (const auto before = known.object(text)) return *before;
	const auto result = without(text);
	known.insert(text, new QString(result));
	return result;
}
