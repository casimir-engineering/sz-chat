#pragma once

#include "ChatAgentRun.h"

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QSet>
#include <QtCore/QStringList>
#include <QtCore/QVariantMap>

// The table of what the Assistant can do (assistant-tools.json), and how a call of the model is read by it.
namespace ChatAgent {

// Small letters without accents, to compare names.
[[nodiscard]] QString plain(const QString &text);
// Every word of it is somewhere in the name.
[[nodiscard]] bool found(const QString &words, const QString &name);
[[nodiscard]] QString shortened(const QString &text, int most);

// One folder of a plan, as the model gives it.
struct PlannedFolder {
	QString name;
	QString parent;
	QStringList chats;
};

struct ToolField {
	ToolField() = default;
	ToolField(QString name, const QString &spec);

	[[nodiscard]] QJsonObject schema() const;
	// The value in its proper type. Models write numbers and switches as text now and then.
	[[nodiscard]] QVariant read(const QJsonValue &raw) const;

	QString name, type, about;
	QStringList choices;
	bool optional = false;
	bool ranged = false;
	int least = 0, most = 0;
};

enum class ToolKind {
	Look, // Changes nothing.
	Undo, // Done at once, and can be taken back.
	Ask, // Shows a card first.
	Open, // Shows a page afterwards.
};

struct Tool {
	explicit Tool(const QJsonObject &row);

	[[nodiscard]] QJsonObject schema() const;
	[[nodiscard]] QVariantMap read(const QString &arguments) const;

	QString name, group, about;
	QString always; // What “Always allow this” lets it do. Empty where that isn’t offered.
	QStringList words; // What a person says who asks for exactly this.
	ToolKind kind = ToolKind::Look;
	QList<ToolField> fields;
};

struct Setting {
	explicit Setting(const QJsonObject &row);

	[[nodiscard]] QString values() const;

	QString name, label;
	ToolField field;
};

struct ToolBox {
	static const ToolBox &get();

	[[nodiscard]] const Tool *named(const QString &name) const;
	// The basic ones, and those of the groups that were opened.
	[[nodiscard]] QJsonArray offered(const QSet<QString> &open, const std::function<bool(const Tool&)> &usable) const;

	QString instructions;
	QJsonObject groups;
	QList<Tool> tools;
	QList<Setting> settings;
};

// Whether an answer says that something can’t be done, in the languages people use most here.
[[nodiscard]] bool gaveUp(const QString &text);
// Whether `words` ask for exactly this, in the person’s own words and without a “not” anywhere.
[[nodiscard]] bool askedFor(const QString &words, const Tool &tool, const QStringList &named);

}
Q_DECLARE_METATYPE(QList<ChatAgent::PlannedFolder>)
