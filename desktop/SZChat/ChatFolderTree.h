#pragma once

#include "ChatStyle.h"

#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtCore/QTimer>
#include <QtCore/QVariantAnimation>

class QScrollArea;

namespace ChatUi {

struct TreeFolder {
	QString id, name, parent;
	QString tab; // The heading it is under. Nothing where there are no headings.
	QString chats; // “12 chats”.
	QString path; // The folders it is in, for a search.
	QIcon picture;
	bool marked = false; // It has a picture of its own.
	QJsonObject avatar;
	bool operator==(const TreeFolder &other) const;
};

struct TreeTab {
	QString key, name;
	bool operator==(const TreeTab&) const = default;
};

// Where a folder goes: into the parent, or under a heading, before the one named there or behind all others.
struct TreePlace {
	QString parent, tab, before;
	QString after; // The one above it there, for when the other is gone by then.
	bool operator==(const TreePlace &other) const {
		return parent == other.parent && tab == other.tab && before == other.before;
	}
};

class TreeRow;

// The person’s folders as one list, sorted and nested by dragging.
class FolderTree final : public QWidget {
public:
	FolderTree(QScrollArea *area, const Colors *palette);

	// `nested`: folders can be in folders.
	void setFolders(QList<TreeFolder> folders, QList<TreeTab> tabs, bool nested);
	// How many folders match.
	int search(const QString &query);
	// Where it is now.
	[[nodiscard]] TreePlace placeOf(const QString &id) const;
	void open(const QString &id);
	// Shows for a moment that it has arrived, and says so to a screen reader.
	void land(const QString &id);
	void cancel();
	[[nodiscard]] bool dragging() const;

	std::function<void(const QString &id)> edit;
	std::function<void(const QString &id, QPoint at)> menu;
	std::function<void(const QString &id, const TreePlace &to)> move;

protected:
	bool event(QEvent *event) override;
	void resizeEvent(QResizeEvent *event) override;

private:
	friend class TreeRow;
	struct Line {
		QString id, tab;
		QWidget *view = nullptr;
		int level = 0, top = 0, height = 0;
	};
	struct Target {
		TreePlace place;
		QString into; // Dropped on this folder, not between two.
		int level = 0, y = 0;
	};
	struct Drag {
		QString id;
		QPoint from, at; // On the screen.
		int level = 0, folders = 0;
		std::optional<Target> to;
	};

	[[nodiscard]] const TreeFolder *folder(const QString &id) const;
	[[nodiscard]] QList<const TreeFolder*> inside(const QString &parent, const QString &tab) const;
	[[nodiscard]] bool closed(const QString &id) const;
	[[nodiscard]] int step() const;
	void send(const QString &id, TreePlace to);
	void arrange(bool glide);
	void place(double part);
	void toggle(const QString &id);
	void press(const QString &id, QPoint at);
	void pull(QPoint at);
	void release(bool drop);
	void follow();
	void scroll();
	void paintRows();
	void key(const QString &id, QKeyEvent *event);
	[[nodiscard]] std::optional<Target> aim() const;
	[[nodiscard]] QPoint pictureOf(const QString &id) const;

	QScrollArea *_area = nullptr;
	const Colors *_palette = nullptr;
	QList<TreeFolder> _folders;
	QList<TreeTab> _tabs;
	bool _nested = false;
	QString _query;
	QList<Line> _lines;
	QHash<QString, TreeRow*> _rows;
	QList<QWidget*> _words; // Headings, and “No folders”.
	QSet<QString> _shut;
	QVariantAnimation _glide;
	QHash<QWidget*, int> _from;
	QString _arrives; // Dropped, it is in its place at once: only the chip flies.
	std::optional<Drag> _drag;
	QString _pressed;
	QPoint _pressedAt;
	QPointer<QWidget> _chip;
	QWidget *_line = nullptr;
	QTimer _edge, _wait;
	QString _waits;
	std::function<void()> _later; // What came in during a drag.

};

}
