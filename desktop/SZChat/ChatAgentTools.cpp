#include "ChatAgentTools.h"

#include "DesktopPch.h"

#include <QtCore/QFile>
#include <QtCore/QJsonDocument>
#include <QtCore/QRegularExpression>

#include <algorithm>

namespace ChatAgent {
namespace {

QStringList strings(const QJsonValue &value) {
	auto result = QStringList();
	for (const auto one : value.toArray()) result.append(one.toString());
	return result;
}

QList<PlannedFolder> planned(const QJsonValue &raw) {
	const auto list = raw.isArray() ? raw.toArray() : QJsonDocument::fromJson(raw.toString().toUtf8()).array();
	if (!raw.isArray() && list.isEmpty()) throw Refusal{ u"folders must be a list of folders, each with name, in and chats."_q };
	auto result = QList<PlannedFolder>();
	for (const auto value : list) {
		if (!value.isObject()) throw Refusal{ u"Each folder of the plan is an object with name, in and chats."_q };
		const auto row = value.toObject();
		for (const auto &key : row.keys()) {
			if (key != u"name" && key != u"in" && key != u"chats") {
				throw Refusal{ u"A folder of the plan has no field %1. It has: name, in, chats."_q.arg(key) };
			}
		}
		auto one = PlannedFolder{ row[u"name"].toString().simplified(), row[u"in"].toString().simplified(), {} };
		if (one.name.isEmpty()) throw Refusal{ u"A folder of the plan has no name."_q };
		const auto chats = row[u"chats"];
		if (!chats.isUndefined() && !chats.isNull() && !chats.isArray()) throw Refusal{ u"chats must be a list of references."_q };
		for (const auto chat : chats.toArray()) {
			if (!chat.isString()) throw Refusal{ u"chats must hold references."_q };
			one.chats.append(chat.toString());
		}
		result.append(one);
	}
	return result;
}

}

QString plain(const QString &text) {
	auto result = QString();
	for (const auto letter : text.normalized(QString::NormalizationForm_KD)) if (!letter.isMark()) result.append(letter);
	return result.toLower();
}

// Where `part` is in `text` as something of its own, not inside a longer word or name. Both come from plain().
qsizetype placeOf(const QString &text, const QString &part, qsizetype from) {
	// Chinese, Japanese, Thai and its neighbours have no spaces between words.
	const auto joined = [](QChar one) {
		const auto code = one.unicode();
		return one.isLetterOrNumber() && code < 0x2E80 && !(code >= 0x0E00 && code <= 0x0EFF) && !(code >= 0x1000 && code <= 0x109F) && !(code >= 0x1780 && code <= 0x17FF);
	};
	const auto at = [&](qsizetype place) { return place >= 0 && place < text.size() ? text.at(place) : QChar(); };
	const auto runsOn = [&](QChar edge, QChar next, QChar beyond) {
		return joined(edge) && (joined(next) || (u"-_@\u2010\u2011"_q.contains(next) && joined(beyond)));
	};
	if (part.isEmpty()) return -1;
	for (auto place = text.indexOf(part, from); place >= 0; place = text.indexOf(part, place + 1)) {
		const auto end = place + part.size();
		if (!runsOn(part.front(), at(place - 1), at(place - 2)) && !runsOn(part.back(), at(end), at(end + 1))) return place;
	}
	return -1;
}

bool found(const QString &words, const QString &name) {
	const auto whole = plain(name);
	const auto parts = plain(words).split(QRegularExpression(u"\\s+"_q), Qt::SkipEmptyParts);
	return std::ranges::all_of(parts, [&](const QString &part) { return whole.contains(part); });
}

QString shortened(const QString &text, int most) {
	const auto line = text.simplified();
	return line.size() <= most ? line : line.left(most).trimmed() + u'…';
}

ToolField::ToolField(QString named, const QString &spec)
: name(std::move(named)) {
	if (name.endsWith(u'?')) {
		optional = true;
		name.chop(1);
	}
	about = spec.section(u'|', 1);
	const auto kind = spec.section(u'|', 0, 0);
	type = kind.section(u':', 0, 0);
	const auto detail = kind.section(u':', 1);
	if (type == u"one") choices = detail.split(u',');
	if (type == u"int") {
		ranged = true;
		least = detail.section(u'-', 0, 0).toInt();
		most = detail.section(u'-', 1).toInt();
	}
}

QJsonObject ToolField::schema() const {
	const auto text = QJsonObject{ { u"type"_q, u"string"_q } };
	auto result = QJsonObject{ { u"type"_q, type == u"chats" || type == u"lines" || type == u"plan" ? u"array"_q
		: type == u"int" ? u"integer"_q : type == u"on" ? u"boolean"_q : u"string"_q } };
	if (type == u"chats" || type == u"lines") result.insert(u"items"_q, text);
	if (type == u"plan") {
		const auto said = [](const QString &about) { return QJsonObject{ { u"type"_q, u"string"_q }, { u"description"_q, about } }; };
		result.insert(u"items"_q, QJsonObject{
			{ u"type"_q, u"object"_q },
			{ u"properties"_q, QJsonObject{
				{ u"name"_q, said(u"Name of the folder"_q) },
				{ u"in"_q, said(u"Name of the folder it goes into, from this plan or already there. Leave out for the top level"_q) },
				{ u"chats"_q, QJsonObject{ { u"type"_q, u"array"_q }, { u"items"_q, text },
					{ u"description"_q, u"Chats that go into it (references such as c3)"_q } } },
			} },
			{ u"required"_q, QJsonArray{ u"name"_q } },
			{ u"additionalProperties"_q, false },
		});
	}
	if (!choices.isEmpty()) result.insert(u"enum"_q, QJsonArray::fromStringList(choices));
	if (ranged) {
		result.insert(u"minimum"_q, least);
		result.insert(u"maximum"_q, most);
	}
	const auto form = type == u"chat" ? u" (a reference such as c3)"_q
		: type == u"chats" ? u" (references such as c3)"_q
		: type == u"message" ? u" (a reference such as m7)"_q
		: type == u"folder" ? u" (its name)"_q : QString();
	result.insert(u"description"_q, (about.isEmpty() ? name : about) + form);
	return result;
}

QVariant ToolField::read(const QJsonValue &raw) const {
	const auto text = raw.toString().trimmed();
	const auto must = [this](const QString &what) { return Refusal{ name + u" must be "_q + what }; };
	if (type == u"int") {
		auto fine = raw.isDouble();
		const auto number = fine ? raw.toDouble() : text.toDouble(&fine);
		if (!fine || number != std::floor(number) || number < least || number > most) {
			throw must(u"a whole number from %1 to %2."_q.arg(least).arg(most));
		}
		return int(number);
	} else if (type == u"on") {
		if (raw.isBool()) return raw.toBool();
		const auto word = text.toLower();
		if (word == u"true" || word == u"on" || word == u"yes") return true;
		if (word == u"false" || word == u"off" || word == u"no") return false;
		throw must(u"true or false."_q);
	} else if (type == u"one") {
		for (const auto &choice : choices) if (!choice.compare(text, Qt::CaseInsensitive)) return choice;
		throw must(u"one of: %1."_q.arg(choices.join(u", "_q)));
	} else if (type == u"plan") {
		return QVariant::fromValue(planned(raw));
	} else if (type == u"lines") {
		if (!raw.isArray()) throw must(u"a list of texts."_q);
		auto lines = QStringList();
		for (const auto one : raw.toArray()) {
			const auto line = one.toVariant().toString().simplified().left(200);
			if (!line.isEmpty() && !lines.contains(line)) lines.append(line);
		}
		return lines;
	} else if (type == u"chats") {
		auto refs = raw.isArray() ? QStringList() : text.split(QRegularExpression(u"[,\\s]+"_q), Qt::SkipEmptyParts);
		if (!raw.isArray() && !raw.isString()) throw must(u"a list of references."_q);
		for (const auto one : raw.toArray()) {
			if (!one.isString()) throw Refusal{ name + u" must hold references."_q };
			refs.append(one.toString());
		}
		refs.removeDuplicates();
		return refs;
	}
	const auto whole = type == u"text";
	if (!raw.isString() || raw.toString().size() > (whole ? 32000 : 2000) || raw.toString().contains(QChar(0))) throw must(u"given as text."_q);
	const auto value = whole ? text : text.simplified();
	if (value.isEmpty() && !optional && name != u"emoji") throw must(u"given as text."_q);
	return value;
}

Tool::Tool(const QJsonObject &row)
: name(row[u"name"].toString())
, group(row[u"group"].toString())
, about(row[u"about"].toString())
, ability(row[u"switch"].toString())
, aboutOffline(row[u"about_offline"].toString())
, always(row[u"always"].toString()) {
	const auto type = row[u"kind"].toString();
	kind = type == u"undo" ? ToolKind::Undo : type == u"ask" ? ToolKind::Ask : type == u"open" ? ToolKind::Open : ToolKind::Look;
	const auto takes = row[u"takes"].toObject();
	for (auto i = takes.begin(); i != takes.end(); ++i) fields.append(ToolField(i.key(), i.value().toString()));
}

Tool Tool::offline() const {
	auto result = *this;
	if (aboutOffline.isEmpty()) return result;
	result.about = aboutOffline;
	result.fields.removeIf([](const ToolField &field) {
		return field.name == u"website" || field.name == u"search" || field.name == u"address";
	});
	return result;
}

QList<Ability> abilities() {
	return {
		{ u"read"_q, QObject::tr("Read chats you choose"), QObject::tr("None until you choose them."), u"reading chats"_q },
		{ u"write"_q, QObject::tr("Write and change messages"), QObject::tr("Also delete messages and chats, call, and block or remove friends. "
			"It asks you first, unless you allowed it for good."), u"writing, changing and deleting messages, calls, groups, adding, blocking or removing friends, and the person’s name"_q },
		{ u"sort"_q, QObject::tr("Folders and pictures"), QObject::tr("Also pin, mute, archive and mark chats as read."),
			u"changing folders and pictures, and pinning, muting, archiving chats or marking them as read"_q },
		{ u"web"_q, QObject::tr("Look things up on the web"), QObject::tr("What it searches for goes to DuckDuckGo or Bing."), u"the web"_q },
		{ u"settings"_q, QObject::tr("Change settings of the app"), {}, u"changing settings of the app"_q },
	};
}

QJsonObject Tool::schema() const {
	auto properties = QJsonObject();
	auto required = QJsonArray();
	for (const auto &field : fields) {
		properties.insert(field.name, field.schema());
		if (!field.optional) required.append(field.name);
	}
	return {
		{ u"type"_q, u"function"_q },
		{ u"function"_q, QJsonObject{
			{ u"name"_q, name },
			{ u"description"_q, about },
			{ u"parameters"_q, QJsonObject{ { u"type"_q, u"object"_q }, { u"properties"_q, properties },
				{ u"required"_q, required }, { u"additionalProperties"_q, false } } },
		} },
	};
}

QVariantMap Tool::read(const QString &arguments) const {
	auto error = QJsonParseError();
	const auto document = QJsonDocument::fromJson((arguments.trimmed().isEmpty() ? u"{}"_q : arguments).toUtf8(), &error);
	if (!document.isObject()) {
		throw Refusal{ u"The arguments aren’t valid JSON."_q
			+ (arguments.size() > 4000 ? u" They may have been cut off. Do it in smaller parts."_q : QString()) };
	}
	const auto given = document.object();
	for (const auto &key : given.keys()) {
		if (std::ranges::any_of(fields, [&](const ToolField &field) { return field.name == key; })) continue;
		auto names = QStringList();
		for (const auto &field : fields) names.append(field.name);
		throw Refusal{ u"%1 has no field %2. It has: %3."_q.arg(name, key, names.join(u", "_q)) };
	}
	auto result = QVariantMap();
	for (const auto &field : fields) {
		const auto raw = given[field.name];
		if (raw.isUndefined() || raw.isNull() || (field.optional && raw.isString() && raw.toString().isEmpty())) {
			if (!field.optional) throw Refusal{ field.name + u" is missing."_q };
		} else {
			result.insert(field.name, field.read(raw));
		}
	}
	return result;
}

Setting::Setting(const QJsonObject &row)
: name(row[u"name"].toString())
, label(row[u"label"].toString())
, field(u"value"_q, row[u"value"].toString()) {
}

QString Setting::values() const {
	return field.type == u"one" ? field.choices.join(u", "_q)
		: field.type == u"int" ? u"%1 to %2"_q.arg(field.least).arg(field.most)
		: field.type == u"on" ? u"on or off"_q : field.about;
}

const ToolBox &ToolBox::get() {
	static const auto box = [] {
		auto file = QFile(u":/szchat/assistant-tools.json"_q);
		(void)file.open(QIODevice::ReadOnly);
		const auto source = QJsonDocument::fromJson(file.readAll()).object();
		auto result = ToolBox();
		result.instructions = source[u"instructions"].toString();
		result.groups = source[u"groups"].toObject();
		for (const auto row : source[u"tools"].toArray()) result.tools.append(Tool(row.toObject()));
		for (const auto row : source[u"settings"].toArray()) result.settings.append(Setting(row.toObject()));
		return result;
	}();
	return box;
}

const Tool *ToolBox::named(const QString &name) const {
	for (const auto &tool : tools) if (tool.name == name) return &tool;
	return nullptr;
}

QJsonArray ToolBox::offered(const QSet<QString> &open, const std::function<std::optional<Tool>(const Tool&)> &fit) const {
	auto result = QJsonArray();
	auto there = QSet<QString>();
	auto parted = QSet<QString>();
	for (const auto &tool : tools) {
		if (tool.group.isEmpty()) continue;
		if (fit(tool)) there.insert(tool.group);
		else if (tool.name != u"call") parted.insert(tool.group); // That one also comes and goes by itself.
	}
	// What is in a group. Where a part of it isn’t there, the names of the others say it.
	const auto inside = [&](const QString &group) {
		auto names = QStringList();
		for (const auto &tool : tools) if (tool.group == group && fit(tool)) names.append(tool.name);
		return parted.contains(group) ? names.join(u", "_q) : groups[group].toString();
	};
	for (const auto &tool : tools) {
		if (!tool.group.isEmpty() && !open.contains(tool.group)) continue;
		if (tool.name == u"more_tools" && there.isEmpty()) continue;
		const auto fitting = fit(tool);
		if (!fitting) continue;
		auto row = fitting->schema();
		if (tool.name == u"more_tools") {
			auto parts = QStringList();
			for (auto i = groups.begin(); i != groups.end(); ++i) if (there.contains(i.key())) parts.append(i.key() + u": "_q + inside(i.key()));
			auto function = row[u"function"].toObject();
			function.insert(u"description"_q, tool.about + u' ' + parts.join(u"; "_q) + u'.');
			row.insert(u"function"_q, function);
		}
		result.append(row);
	}
	return result;
}

bool gaveUp(const QString &text) {
	static const auto signs = QRegularExpression(
		u"can[’']?t\\b|\\bcannot\\b|\\bunable\\b|\\bnot able\\b|\\bno (?:\\w+[- ]){0,3}(?:tools?|controls?|functions?|options?|way)\\b"
		u"|n[’']t (?:have|support|allow|include)\\b|\\bnot (?:possible|available|supported)\\b|kann (?:\\w+ ){0,4}nicht|nicht möglich"
		u"|keine Möglichkeit|peux pas|impossible|pas possible|no puedo|не могу|无法|不能|没法|不支持|做不到|没有办法"_q,
		QRegularExpression::CaseInsensitiveOption | QRegularExpression::UseUnicodePropertiesOption);
	return signs.match(text).hasMatch();
}

}
