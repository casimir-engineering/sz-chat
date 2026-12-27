#pragma once

#include <QtCore/QString>

// Photos as they go out in a linked chat: small enough for a slow line, and without what a camera wrote into them.
namespace ChatOutgoing {

struct File {
	QString path, name;
};
// Whether it could go out smaller. Nothing for a picture that moves, or a small PNG such as a picture of the screen.
[[nodiscard]] bool isPhoto(const QString &path);
// What goes out in its place. Of a picture that is always a copy, if `original` only without its place: the chat shows it, whatever
// becomes of the file, until the message is deleted. The helper does that for what lies in its own folder “Outgoing”.
[[nodiscard]] File ready(const File &file, bool original);
// Where nothing was sent after all.
void forget(const File &copy);

}
