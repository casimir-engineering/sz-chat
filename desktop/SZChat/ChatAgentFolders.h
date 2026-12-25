#pragma once

#include "ChatAgentTools.h"

// The person’s folders, and many of them put in order in one go: worked out first, shown as a whole, then done and undone as one.
namespace ChatAgent {

struct Folder {
	QString id, name, parent;
	QStringList chats;
	QString tab; // Where the person put it, for the way back. The model never hears of it.
};

struct Folders {
	static Folders read(const QJsonObject &state);

	[[nodiscard]] const Folder *with(const QString &id) const;
	[[nodiscard]] const Folder *called(const QString &name) const;
	[[nodiscard]] QStringList inside(const QString &parent) const; // In the person’s order.
	[[nodiscard]] bool within(QString folder, const QString &outer) const; // Also true for the folder itself.

	[[nodiscard]] QString linked(const QString &tab) const; // Nothing for that of an app that isn’t linked any more.

	int revision = 0;
	bool nested = false;
	QStringList tabs; // That are there to put a folder in.
	QList<Folder> items;
};

[[nodiscard]] QJsonObject folderChats(QStringView op, const QString &folder, const QStringList &chats);
[[nodiscard]] QJsonObject placeFolder(const QString &folder, const QString &parent, int place = -1, const QString &tab = {});
// The one the person means, also where its name is written a little differently.
[[nodiscard]] Folder folderFor(const Folders &all, const QString &name);

// A line of the plan on the card.
struct PlanRow {
	int depth = 0;
	QString name;
	bool made = false;
	QStringList chats; // References of those that come in.
};

using ApplyFolders = std::function<Task<Folders>(std::function<QJsonArray(const Folders&)>)>;

class FolderPlan final {
public:
	// `take`: these chats leave the folders they are in now.
	FolderPlan(Folders base, const QList<PlannedFolder> &given, bool take);

	[[nodiscard]] int made() const;
	[[nodiscard]] QStringList chats() const;
	[[nodiscard]] bool empty() const;
	[[nodiscard]] QList<PlanRow> rows() const;

	// Does it all through `apply`. If a part fails, back() takes back the parts before it.
	Task<> run(ApplyFolders apply);
	// The way back, as one change. What the person did with these folders in between stays, and a chat that isn’t there
	// any more is left out.
	[[nodiscard]] QJsonArray back(const Folders &now, const std::function<bool(const QString&)> &there) const;

	struct Step {
		QString name, folder; // Without `folder` it is made.
		QString parent;
		bool moves = false;
		QStringList add;
	};
	[[nodiscard]] const QList<Step> &steps() const { return _steps; }
	[[nodiscard]] const QHash<QString, QStringList> &leave() const { return _leaving; } // Folder to the chats that leave it.

private:
	Folders _base;
	QList<Step> _steps;
	QHash<QString, QStringList> _leaving;
	QHash<QString, QString> _created;

};

}
