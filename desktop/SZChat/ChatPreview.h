#pragma once

#include <QImage>
#include <QPixmap>
#include <QString>

class QWidget;

namespace ChatPreview {

bool show(QWidget *parent, const QString &path);
// A kind of picture that SZ Chat shows itself.
bool isPicture(const QString &extension);
QImage picture(const QString &path);
// A picture the person chose to send, from anywhere, at most this wide or high.
QImage chosen(const QString &path, int side);
// Scaled to fit, or cut to fill, and remembered. Empty for anything but a picture we can show.
QPixmap thumbnail(const QString &path, QSize box, bool fill = false);
// With the Mac’s own app, for documents, sound and video.
bool open(const QString &path);
bool save(const QString &path, const QString &target);
QString computerName();
bool share(QWidget *parent, const QString &path);

}
