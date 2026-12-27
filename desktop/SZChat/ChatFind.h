#pragma once

#include <QtCore/QStringList>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QLineEdit>

#include <functional>

class QListWidget;
class QListWidgetItem;
class QVBoxLayout;

namespace ChatUi {

// The search field of every list that a person picks from. It is there only when the list is long.
class ListSearch final : public QLineEdit {
public:
	static constexpr auto kShort = 5;

	struct Count {
		int all = 0;
		int shown = 0;
	};
	// Shows what matches, and says how many entries there are.
	using Filter = std::function<Count(const QString &query)>;

	ListSearch(QWidget *list, Filter filter);
	// Call it once the list is filled. Later changes are noticed.
	static ListSearch *above(QListWidget *list, QVBoxLayout *box, const QString &placeholder = {});
	// Every word has to be somewhere in it, as it is written or, for Chinese, as it is spoken. Capitals and accents don’t matter.
	[[nodiscard]] static bool matches(const QString &text, const QString &query);

	// More will come than there is yet.
	void expect(int count);
	void refresh();
	// Asked for the rest of a list that comes in parts, so that a search misses nobody.
	std::function<void()> loadMore;

private:
	bool eventFilter(QObject *object, QEvent *event) override;
	void keyPressEvent(QKeyEvent *event) override;
	void place();

	QWidget *_list = nullptr;
	QWidget *_nothing = nullptr;
	Filter _filter;
	int _expected = 0;
	bool _waiting = false;

};

// A caption between entries. It is no entry itself.
QListWidgetItem *listCaption(QListWidget *list, const QString &text);

// Finds an entry by more than what it shows.
void setSearchWords(QListWidgetItem *item, const QString &words);

struct Choice {
	QString id;
	QString text;
	bool checkable = false;
	bool checked = false;
	bool always = false; // Stays while searching, such as “New folder…”.
};

// A long menu, with its search.
QWidget *pickFrom(QWidget *parent, QPoint place, int width, const QList<Choice> &choices, std::function<void(QString)> done, const QString &title = {});

// A dropdown that can be searched when it is long.
class LongCombo final : public QComboBox {
public:
	using QComboBox::QComboBox;
	void showPopup() override;

};

}
