#pragma once

#include <QImage>
#include <QPixmap>
#include <QString>
#include <QStringList>

#include <functional>

class QDialog;
class QMovie;
class QObject;
class QWidget;

namespace ChatPreview {

// What else can be done with the picture on show. It gets the window and the file.
struct Choice {
	QString name, words;
	std::function<void(QDialog *, const QString &)> run;
	// Where it depends on the picture on show, its words then. Empty: not for this one.
	std::function<QString(const QString &)> wordsFor;
};

// Without a title it carries the file’s name. With one it is a picture, whatever its file is called.
// `all` are the pictures it is one of, in their order. The person can go through them.
bool show(QWidget *parent, const QString &path, const QString &title = {}, const QStringList &all = {},
	const QList<Choice> &choices = {});
// The window of a picture that is only here as a small copy yet. What is asked of it after it was closed does nothing.
struct Coming {
	std::function<void(const QString &path)> arrived; // The picture itself takes the small copy’s place.
	std::function<void(const QString &words)> note;
};
// `little`, the small copy, is one of `all`. Without `arrived` it couldn’t be shown.
Coming coming(QWidget *parent, const QString &little, const QString &title, const QString &note, const QStringList &all,
	const QList<Choice> &choices);
// What became of a choice, in its window. The choices are looked at again.
void say(QDialog *window, const QString &words);
// A kind of picture that SZ Chat shows itself.
bool isPicture(const QString &extension);
QImage picture(const QString &path);
// A picture the person chose to send, from anywhere, at most this wide or high. `checked`: it came from someone else.
QImage chosen(const QString &path, int side, bool checked = false);
// A picture that a model sent. The same limits as for one from another person.
QImage received(QByteArray bytes);
// Scaled to fit, or cut to fill, and remembered. Empty for anything but a picture we can show.
QPixmap thumbnail(const QString &path, QSize box, bool fill = false);
// As large as a photo is in a notification.
inline constexpr auto kAlertPhoto = QSize(1024, 1024);
// Of a picture that moves, scaled to this size. Null for one that stands still, or that Qt can’t play.
QMovie *movie(const QString &path, QSize size, QObject *parent);
// With the Mac’s own app, for documents, sound and video.
bool open(const QString &path);
bool save(const QString &path, const QString &target);
QString computerName();
// With `words` for apps that take them, where the system can pass them on.
bool share(QWidget *parent, const QString &path, const QString &words = {});

}
