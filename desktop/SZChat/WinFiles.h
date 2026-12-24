#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>
#include <QtGui/QImage>

namespace WinFiles {

// The bytes of a file that SZ Chat itself received: from its own folders or directly from Downloads, and only an
// ordinary file there, never something that a link leads to. Empty for anything else.
QByteArray readPrivate(const QString &path, int limit);
// With Windows' own reader, upright and at most this wide or high. Knows HEIC where the person has Microsoft's
// extension for it. A picture that came from someone else is checked: a small file can claim a huge size.
QImage decode(const QByteArray &bytes, int side, bool checked);
// As for any file that came from someone else, Windows asks before running it.
void mark(const QString &path);
// The computer as its maker calls it, for a feedback message.
QString model();
// Settings that a card in Add friends points to. True if Windows opened them, or made the change the person allowed.
bool openSettings(class QWidget *window, const QString &target);

}
