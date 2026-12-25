#include "ChatAssistantFiles.h"

#include "DesktopPch.h"

#include <QtCore/QDateTime>
#include <QtCore/QHash>
#include <QtCore/QObject>
#include <QtCore/QRegularExpression>
#include <QtCore/QSet>
#include <QtCore/QXmlStreamReader>
#include <QtCore/QtEndian>

#include <algorithm>
#include <cmath>
#include <functional>
#include <map>

// The Mac has this decoder. On Windows it is the one inside Qt.
#ifdef Q_OS_WIN
#include <QtZlib/zlib.h>
#else
#include <zlib.h>
#endif

// The words of Word, Excel and PowerPoint files. They are archives with XML in them.
using namespace ChatUi;

namespace {

constexpr auto kParts = qint64(100) * 1024 * 1024; // A small file can unpack to an endless one, so all its parts together only give so much.
constexpr auto kText = 5000000;
constexpr auto kShared = 10000000;
constexpr auto kNames = 2000;
constexpr auto kFormat = 1000; // Letters of how a number looks.

// There is more in the file than anyone could send.
struct Enough {};

class Archive {
public:
	struct Entry {
		QString name;
		qint64 packed = 0, size = 0, at = 0;
		int method = 0;
		bool locked = false;
	};

	explicit Archive(const QByteArray &bytes) : _bytes(bytes) {
		constexpr auto kEnd = 22, kHead = 46;
		auto end = qint64(-1);
		for (auto at = bytes.size() - kEnd; at >= std::max<qint64>(0, bytes.size() - kEnd - 0xffff); --at) {
			if (number<quint32>(at) == 0x06054b50) {
				end = at;
				break;
			}
		}
		if (end < 0) throw Damaged();
		const auto count = number<quint16>(end + 10);
		auto at = qint64(number<quint32>(end + 16));
		for (auto i = 0; i != count; ++i) {
			if (number<quint32>(at) != 0x02014b50) throw Damaged();
			auto one = Entry();
			const auto flags = number<quint16>(at + 8);
			one.locked = flags & 1;
			one.method = number<quint16>(at + 10);
			one.packed = number<quint32>(at + 20);
			one.size = number<quint32>(at + 24);
			const auto name = number<quint16>(at + 28), extra = number<quint16>(at + 30), note = number<quint16>(at + 32);
			one.at = number<quint32>(at + 42);
			if (at + kHead + name + extra > bytes.size()) throw Damaged();
			const auto called = bytes.mid(at + kHead, name);
			one.name = writtenText(called).value_or(QString::fromLatin1(called));
			// Sizes that some programs write in the longer way.
			for (auto from = at + kHead + name, to = from + extra; from + 4 <= to;) {
				const auto kind = number<quint16>(from), length = number<quint16>(from + 2);
				auto next = from + 4;
				if (kind == 1) for (const auto field : { &one.size, &one.packed, &one.at }) {
					if (*field != 0xffffffff || next + 8 > from + 4 + length) continue;
					*field = qint64(number<quint64>(next));
					next += 8;
				}
				from += 4 + length;
			}
			if (!one.name.endsWith(u'/')) {
				if (!_places.contains(one.name)) _places.insert(one.name, entries.size());
				entries.append(one);
			}
			at += kHead + name + extra + note;
		}
	}

	[[nodiscard]] bool has(const QString &name) const {
		return _places.contains(name);
	}
	// Empty if there is no such part. It is `cut` where all parts together became too much.
	[[nodiscard]] QByteArray part(const QString &name, bool &cut) const {
		const auto place = _places.constFind(name);
		if (place == _places.constEnd()) return {};
		const auto one = &entries.at(*place);
		if (one->locked || one->at < 0 || one->packed < 0 || number<quint32>(one->at) != 0x04034b50) throw Damaged();
		const auto from = one->at + 30 + number<quint16>(one->at + 26) + number<quint16>(one->at + 28);
		if (from > _bytes.size() || one->packed > _bytes.size() - from) throw Damaged();
		if (!one->method) {
			const auto result = _bytes.mid(from, std::min(one->packed, _left));
			cut = result.size() < one->packed;
			_left -= result.size();
			return result;
		}
		if (one->method != 8) throw Damaged();
		return unpacked(from, one->packed, cut);
	}

	QList<Entry> entries;

private:
	template <typename Number>
	[[nodiscard]] Number number(qint64 at) const {
		if (at < 0 || at > _bytes.size() - qint64(sizeof(Number))) throw Damaged();
		return qFromLittleEndian<Number>(_bytes.constData() + at);
	}
	[[nodiscard]] QByteArray unpacked(qint64 from, qint64 size, bool &cut) const {
		auto stream = z_stream();
		stream.next_in = reinterpret_cast<Bytef*>(const_cast<char*>(_bytes.constData() + from));
		stream.avail_in = uInt(size);
		if (inflateInit2(&stream, -MAX_WBITS) != Z_OK) throw Damaged();
		auto result = QByteArray();
		auto piece = QByteArray(256 * 1024, Qt::Uninitialized);
		auto state = Z_OK;
		while (state == Z_OK && result.size() <= _left) {
			stream.next_out = reinterpret_cast<Bytef*>(piece.data());
			stream.avail_out = uInt(piece.size());
			state = inflate(&stream, Z_NO_FLUSH);
			result.append(piece.constData(), piece.size() - qsizetype(stream.avail_out));
		}
		inflateEnd(&stream);
		cut = result.size() > _left;
		if (cut) result.truncate(_left);
		else if (state != Z_STREAM_END) throw Damaged();
		_left -= result.size();
		return result;
	}

	const QByteArray &_bytes;
	QHash<QString, qsizetype> _places;
	mutable qint64 _left = kParts;
};

struct Collected {
	QString text;

	void add(QStringView more) {
		if (text.size() + more.size() > kText) throw Enough();
		text += more;
	}
	void titled(const QString &title, bool always, const std::function<void()> &fill) {
		const auto before = text.size();
		add(u"\n\n[%1]\n"_q.arg(title));
		const auto start = text.size();
		fill();
		if (!always && QStringView(text).mid(start).trimmed().isEmpty()) text.truncate(before);
	}
	// The end of a cell: what is in it stays in one line.
	void cell(qsizetype from) {
		from = std::min(from, text.size());
		const auto inside = text.mid(from).trimmed().replace(u'\n', u' ');
		text.truncate(from);
		add(inside + u'\t');
	}
};

using Xml = QXmlStreamReader;

void each(const Archive &archive, const QString &name, const std::function<void(Xml &)> &act) {
	auto cut = false;
	const auto bytes = archive.part(name, cut);
	if (bytes.isEmpty() && !cut) return;
	auto xml = Xml(bytes);
	while (!xml.atEnd()) {
		xml.readNext();
		if (!xml.hasError()) act(xml);
	}
	if (cut) throw Enough();
	if (xml.hasError()) throw Damaged();
}

QString attribute(const Xml &xml, QStringView name) {
	for (const auto &one : xml.attributes()) if (one.name() == name && one.prefix().isEmpty()) return one.value().toString();
	return {};
}

// The id of another part of the file.
QString linked(const Xml &xml) {
	for (const auto &one : xml.attributes()) if (one.name() == u"id" && !one.prefix().isEmpty()) return one.value().toString();
	return {};
}

// Text in paragraphs and tables, as Word and PowerPoint write it.
void words(const Archive &archive, const QString &name, Collected &out) {
	auto run = 0, twice = 0; // Older programs get a second version of some parts, with the same text.
	auto written = false;
	auto cells = QList<qsizetype>();
	each(archive, name, [&](Xml &xml) {
		const auto tag = xml.name();
		if (xml.isStartElement()) {
			if (tag == u"Fallback") ++twice;
			else if (tag == u"r" || tag == u"fld") ++run;
			else if (tag == u"t") written = run > 0;
			else if (tag == u"tab") { if (run > 0 && !twice) out.add(u"\t"); }
			else if (tag == u"br" || tag == u"cr") { if (!twice) out.add(u"\n"); }
			else if (tag == u"tc") cells.append(out.text.size());
		} else if (xml.isCharacters()) {
			if (written && !twice) out.add(xml.text());
		} else if (xml.isEndElement()) {
			if (tag == u"Fallback") --twice;
			else if (tag == u"r" || tag == u"fld") --run;
			else if (tag == u"t") written = false;
			else if (tag == u"p") { if (!twice) out.add(u"\n"); }
			else if (tag == u"tc") { if (!cells.isEmpty()) out.cell(cells.takeLast()); }
			else if (tag == u"tr") out.add(u"\n");
		}
	});
}

// The parts of the file that this one points to, by the ids it uses for them.
std::map<QString, QString> links(const Archive &archive, const QString &name) {
	const auto folder = name.section(u'/', 0, -2);
	auto result = std::map<QString, QString>();
	each(archive, folder + u"/_rels/"_q + name.section(u'/', -1) + u".rels"_q, [&](Xml &xml) {
		if (!xml.isStartElement() || xml.name() != u"Relationship" || attribute(xml, u"TargetMode") == u"External") return;
		const auto target = attribute(xml, u"Target");
		auto path = QStringList();
		for (const auto &step : (target.startsWith(u'/') ? target : folder + u'/' + target).split(u'/')) {
			if (step == u"..") { if (!path.isEmpty()) path.removeLast(); }
			else if (!step.isEmpty() && step != u".") path.append(step);
		}
		result[attribute(xml, u"Id")] = path.join(u'/');
	});
	return result;
}

// Which looks show a number as a day or a time.
QList<bool> dayLooks(const Archive &archive) {
	static const auto aside = QRegularExpression(u"\"[^\"]*\"|\\\\.|\\[(?![hms]+\\])[^\\]]*\\]"_q);
	static const auto sign = QRegularExpression(u"[ymdhsYMDHS]"_q);
	auto own = std::map<int, bool>();
	auto result = QList<bool>();
	auto cells = false;
	each(archive, u"xl/styles.xml"_q, [&](Xml &xml) {
		if (xml.isEndElement() && xml.name() == u"cellXfs") cells = false;
		if (!xml.isStartElement()) return;
		if (xml.name() == u"cellXfs") cells = true;
		const auto id = attribute(xml, u"numFmtId").toInt();
		if (xml.name() == u"numFmt") {
			own[id] = attribute(xml, u"formatCode").left(kFormat).remove(aside).section(u';', 0, 0).contains(sign);
		} else if (cells && xml.name() == u"xf") {
			const auto known = own.find(id);
			result.append(known != own.end() ? known->second
				: (id >= 14 && id <= 22) || (id >= 27 && id <= 36) || (id >= 45 && id <= 47) || (id >= 50 && id <= 58));
		}
	});
	return result;
}

QString day(const QString &value, bool since1904) {
	auto fine = false;
	const auto number = value.toDouble(&fine);
	if (!fine || !(number >= 0 && number < 2958466)) return value;
	const auto seconds = qint64(std::llround(number * 86400));
	const auto two = [](qint64 part) { return u"%1"_q.arg(part, 2, 10, QChar(u'0')); };
	const auto time = seconds % 86400;
	const auto clock = two(time / 3600) + u':' + two(time / 60 % 60) + (time % 60 ? u':' + two(time % 60) : QString());
	if (number < 1) return QString::number(seconds / 3600) + u':' + two(seconds / 60 % 60) + u':' + two(seconds % 60);
	// Excel counts a 29 February 1900 that never was.
	const auto start = since1904 ? QDate(1904, 1, 1) : QDate(1899, 12, number < 60 ? 31 : 30);
	const auto date = start.addDays(seconds / 86400).toString(Qt::ISODate);
	return time ? date + u' ' + clock : date;
}

// A line for each row, with its number, and a tab between the cells.
void sheets(const Archive &archive, Collected &out) {
	auto shared = QStringList();
	{
		auto kept = qsizetype(), sound = qsizetype();
		auto text = QString();
		auto written = false;
		each(archive, u"xl/sharedStrings.xml"_q, [&](Xml &xml) {
			const auto tag = xml.name();
			if (xml.isStartElement()) {
				if (tag == u"si") text.clear();
				else if (tag == u"rPh") ++sound; // How the word is spoken.
				else if (tag == u"t") written = !sound;
			} else if (xml.isCharacters()) {
				if (written) text += xml.text();
			} else if (xml.isEndElement()) {
				if (tag == u"rPh") --sound;
				else if (tag == u"t") written = false;
				else if (tag == u"si") {
					kept += text.size() + 1;
					if (kept > kShared) throw Enough();
					shared.append(text);
				}
			}
		});
	}
	const auto days = dayLooks(archive);
	const auto book = u"xl/workbook.xml"_q;
	const auto places = links(archive, book);
	auto since1904 = false;
	auto all = QList<std::pair<QString, QString>>();
	auto seen = QSet<QString>();
	each(archive, book, [&](Xml &xml) {
		if (!xml.isStartElement()) return;
		if (xml.name() == u"workbookPr") {
			const auto set = attribute(xml, u"date1904");
			since1904 = set == u"1" || set == u"true";
		} else if (xml.name() == u"sheet") {
			const auto place = places.find(linked(xml));
			if (place == places.end() || seen.contains(place->second)) return;
			seen.insert(place->second);
			const auto hidden = attribute(xml, u"state").endsWith(u"idden");
			all.append({ attribute(xml, u"name") + (hidden ? u" (hidden)"_q : QString()), place->second });
		}
	});
	for (const auto &[title, place] : all) out.titled(u"Sheet %1. Each line starts with the number of its row."_q.arg(title), true, [&] {
		auto kind = QString(), value = QString();
		auto style = 0, column = 0, next = 0, last = -1, row = 0;
		auto written = false, filled = false;
		each(archive, place, [&](Xml &xml) {
			const auto tag = xml.name();
			if (xml.isStartElement()) {
				if (tag == u"row") {
					auto known = false;
					const auto number = attribute(xml, u"r").toInt(&known);
					row = known ? number : row + 1;
					next = 0;
					last = -1;
					filled = false;
				} else if (tag == u"c") {
					kind = attribute(xml, u"t");
					style = attribute(xml, u"s").toInt();
					auto at = 0;
					for (const auto letter : attribute(xml, u"r")) {
						if (letter < u'A' || letter > u'Z' || at > 16384) break;
						at = at * 26 + (letter.unicode() - u'A' + 1);
					}
					column = at > 0 && at <= 16384 ? at - 1 : last + 1;
					last = column;
					value.clear();
				} else if (tag == u"v" || tag == u"t") written = true;
			} else if (xml.isCharacters()) {
				if (written) value += xml.text();
			} else if (xml.isEndElement()) {
				if (tag == u"v" || tag == u"t") written = false;
				else if (tag == u"c" && !value.isEmpty()) {
					if (!std::exchange(filled, true)) out.add(QString::number(row) + u'\t');
					if (column > next) out.add(QString(column - next, u'\t'));
					auto text = value;
					if (kind == u"s") text = shared.value(value.trimmed().toInt(), value);
					else if (kind == u"b") text = value == u"1" ? u"TRUE"_q : u"FALSE"_q;
					else if ((kind.isEmpty() || kind == u"n") && days.value(style)) text = day(value, since1904);
					out.add(text.replace(u'\n', u' ').replace(u'\t', u' '));
					next = column;
				} else if (tag == u"row" && filled) out.add(u"\n");
			}
		});
	});
}

}

FileInside ChatUi::officeInside(const QByteArray &bytes) {
	const auto archive = Archive(bytes);
	const auto closed = [](const QString &why) { return FileInside{ .text = why }; };
	auto out = Collected();
	auto stopped = false;
	auto names = QStringList();
	for (const auto &one : archive.entries) names.append(one.name);
	try {
		if (archive.has(u"word/document.xml"_q)) {
			words(archive, u"word/document.xml"_q, out);
			const auto parts = std::initializer_list<std::pair<const char*, const char*>>{ { "header", "Header" }, { "footer", "Footer" },
				{ "footnotes", "Footnotes" }, { "endnotes", "Endnotes" }, { "comments", "Comments" } };
			for (const auto &[part, title] : parts) {
				auto mine = names.filter(QRegularExpression(u"^word/%1\\d*\\.xml$"_q.arg(QLatin1String(part))));
				mine.sort();
				for (const auto &name : mine) out.titled(QLatin1String(title), false, [&] { words(archive, name, out); });
			}
		} else if (const auto show = u"ppt/presentation.xml"_q; archive.has(show)) {
			const auto places = links(archive, show);
			auto slides = QStringList();
			auto seen = QSet<QString>();
			each(archive, show, [&](Xml &xml) {
				if (!xml.isStartElement() || xml.name() != u"sldId") return;
				const auto place = places.find(linked(xml));
				if (place == places.end() || seen.contains(place->second)) return;
				seen.insert(place->second);
				slides.append(place->second);
			});
			for (auto i = qsizetype(); i != slides.size(); ++i) {
				out.titled(u"Slide %1"_q.arg(i + 1), true, [&] { words(archive, slides.at(i), out); });
				for (const auto &[id, place] : links(archive, slides.at(i))) {
					if (!place.contains(u"/notesSlides/")) continue;
					out.titled(u"Notes for slide %1"_q.arg(i + 1), false, [&] { words(archive, place, out); });
					break;
				}
			}
		} else if (archive.has(u"xl/workbook.xml"_q)) {
			sheets(archive, out);
		} else {
			// The names are all that is shown of any other archive.
			if (names.isEmpty()) return closed(QObject::tr("There is nothing in this archive."));
			auto lines = QStringList();
			for (const auto &one : archive.entries.mid(0, kNames)) lines.append(u"%1\t%2 bytes"_q.arg(one.name).arg(one.size));
			return { FileInside::Kind::Words, lines.join(u'\n'), names.size() == 1 ? QObject::tr("Only the name of the file in it goes along.")
				: QObject::tr("Only the names of the %1 files in it go along.").arg(names.size()), names.size() > kNames, true };
		}
	} catch (const Enough &) {
		stopped = true;
	}
	const auto text = out.text.trimmed();
	if (text.isEmpty()) return closed(stopped ? QObject::tr("Too large to be read on this computer.") : QObject::tr("There is no text in this file."));
	const auto more = std::ranges::any_of(names, [](const QString &name) {
		return name.contains(u"/media/") || name.contains(u"/charts/") || name.contains(u"/diagrams/");
	});
	return { FileInside::Kind::Words, text, more ? QObject::tr("Pictures and charts in it don’t go along.") : QString(), stopped };
}
