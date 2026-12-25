#pragma once

#include "ChatAgentRun.h"

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QSet>
#include <QtCore/QStringList>
#include <optional>
#include <QtCore/QVariantMap>

// The table of what the Assistant can do (assistant-tools.json), and how a call of the model is read by it.
namespace ChatAgent {

// Small letters without accents, to compare names.
[[nodiscard]] QString plain(const QString &text);
[[nodiscard]] qsizetype placeOf(const QString &text, const QString &part, qsizetype from = 0);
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
	[[nodiscard]] Tool offline() const; // Without what comes from the web.

	QString name, group, about;
	QString ability; // The switch it belongs to. Empty: it is always there.
	QString aboutOffline;
	QString always; // What “Always allow this” lets it do. Empty where that isn’t offered.
	ToolKind kind = ToolKind::Look;
	QList<ToolField> fields;
};

// What the person can turn off for an agent.
struct Ability {
	QString key, title, note;
	QString told; // For the model.
};
[[nodiscard]] QList<Ability> abilities();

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
	[[nodiscard]] QJsonArray offered(const QSet<QString> &open, const std::function<std::optional<Tool>(const Tool&)> &fit) const;

	QString instructions;
	QJsonObject groups;
	QList<Tool> tools;
	QList<Setting> settings;
};

// Whether an answer says that something can’t be done, in the languages people use most here.
[[nodiscard]] bool gaveUp(const QString &text);

}
Q_DECLARE_METATYPE(QList<ChatAgent::PlannedFolder>)
