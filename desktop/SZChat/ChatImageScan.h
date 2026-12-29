#pragma once

#include <QByteArray>
#include <QImage>
#include <QList>
#include <QRectF>
#include <QStringList>

#include <functional>
#include <memory>

class QWidget;

namespace ChatImageScan {

// Places are parts of the upright picture: 0, 0 is its top left corner and 1, 1 its bottom right one.
struct Line {
	QString text;
	QRectF rect;
	QList<QRectF> letters; // One for each QChar, or none where they aren’t known.
};

struct Code {
	QString text;
	QRectF rect;
	QByteArray raw; // The code’s data bytes before they became text, or nothing where the reader doesn’t give them.
};

struct Result {
	QString text;
	QStringList codes;
	QList<Line> lines;
	QList<Code> places; // Where the codes are.
	bool failed = false;
	bool unreadable = false;
};

Result recognize(const QByteArray &data, bool withText = true);
// Whether text can be read here, or only codes.
bool readsText();
bool copy(const QString &value);
// The person marks a part of the screen with what the system has for it. `window` gets out of the way meanwhile.
enum class Taken { Yes, No, NotAllowed, Missing };
void capture(QWidget *window, std::function<void(Taken, QByteArray)> done);
// A QR code for this text, one pixel for each of its squares, with nothing around it.
QImage code(const QString &text);

// Shows the camera and reports the QR codes it sees, on the main thread, until destroyed.
class Camera final {
public:
	struct Handlers {
		std::function<void(QImage)> picture;
		std::function<void(QList<Code>)> codes;
		std::function<void(bool denied)> failed;
	};
	explicit Camera(Handlers handlers);
	~Camera();

private:
	struct Session;
	std::unique_ptr<Session> _session;

};

}
