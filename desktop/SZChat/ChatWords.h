#pragma once

#include <QtCore/QList>
#include <QtCore/QString>
#include <QtCore/QUrl>
#include <optional>

// The signs people write in a message, read as on the phones: **bold**, __italic__, ~~struck~~, ||hidden||, `code` and
// ```a block of code```. A message may mean harm, so nothing else changes how it looks, and a link shows where it leads.
namespace ChatWords {

enum class Mark { Block, Code, Bold, Italic, Strike, Hidden };

struct Marked {
	Mark mark = Mark::Bold;
	int start = 0;
	int end = 0;
};

struct Link {
	int start = 0;
	int length = 0;
	QUrl address;
};

// Where one is written: from its first sign, and what lies between them.
struct Span {
	Mark mark = Mark::Bold;
	int from = 0, start = 0, end = 0, to = 0;
	bool operator==(const Span&) const = default;
};

struct Words {
	QString text; // Without the signs.
	QList<Marked> marks;
	QList<Link> links;

	[[nodiscard]] int hidden() const;
	// Just as long, with other letters for what is hidden.
	[[nodiscard]] QString masked() const;
};

// `cut`: the end of it is missing, so what is hidden goes on to there.
[[nodiscard]] Words read(const QString &raw, bool cut = false);

// Stands for each hidden letter. Where the app draws by itself, bars stand in its place (ChatUi::drawLine).
constexpr auto kCovered = QChar(0x2592);

[[nodiscard]] QList<Span> spans(const QString &raw);

struct Edited {
	QString text;
	int from = 0, to = 0; // The same words as before.
	bool on = false; // Whether they have it now.
};
// Gives the words between two places in the text a look, or takes it away where all of them have it.
// Nothing if the text would then not be read like that.
[[nodiscard]] std::optional<Edited> toggled(const QString &raw, int from, int to, Mark mark);

// To be copied.
[[nodiscard]] QString plain(const QString &raw);
// For everywhere but the message itself: the list of chats, quotes, notifications, what a screen reader says.
[[nodiscard]] QString preview(const QString &raw);
// The same where the system or a label draws it: many fonts don't have that sign.
[[nodiscard]] QString dotted(const QString &raw);
// What a screen reader says in place of the signs.
[[nodiscard]] QString spoken(const QString &shown);
// For the assistant's model, which gets to know only that something is hidden.
[[nodiscard]] QString withheld(const QString &raw);
// A translation can lose the signs. Then all of it is hidden.
[[nodiscard]] QString covering(const QString &original, const QString &translation);

struct Piece {
	QString text;
	bool match = false;
};
// The same for a part out of the middle of a message, with the words that were searched for.
[[nodiscard]] QList<Piece> excerpt(const QList<Piece> &pieces);

}
