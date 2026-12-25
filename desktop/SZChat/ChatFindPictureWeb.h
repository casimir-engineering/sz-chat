#pragma once

#include <QtCore/QObject>
#include <QtCore/QString>
#include <QtGui/QImage>

#include <functional>

namespace ChatUi {

// A picture on somebody’s website.
struct FoundPicture {
	QString small; // Enough for a first look.
	QString full; // What is used.
	QString site; // Whose website it is from.
	QImage ready; // It is here already, square and finished, and needs no fetching.
};

// Pictures from the public web. Only https, only public addresses, no cookies, no scripts, nothing kept, and nothing in a
// request about the person or the computer. What comes back is data from strangers.
// Everything belongs to a `job`: deleting that ends it, and nothing is called any more.
namespace PictureWeb {

struct Search {
	QString words; // What the person wrote. It can name a website.
	QString query; // Empty: made from the words.
	QString site; // The official website, if one is meant.
	bool openverse = true;
};
// Whether an address is on this site or a part of it.
[[nodiscard]] bool within(const QString &address, const QString &site);
// Null if this can’t be opened: not https, not a name, or a name inside somebody’s own network.
[[nodiscard]] QString address(const QString &text);
[[nodiscard]] QString simpleQuery(const QString &words);
// `reached`: false if nobody answered at all.
void find(QObject *job, const Search &what, std::function<void(QList<FoundPicture> found, bool reached)> done);
// At most this wide and high. Null if there is none in time.
void picture(QObject *job, const QString &address, int side, int wait, std::function<void(QImage)> done);

}

}
