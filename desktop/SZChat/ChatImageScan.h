#pragma once

#include <QByteArray>
#include <QImage>
#include <QStringList>

#include <functional>
#include <memory>

namespace ChatImageScan {

struct Result {
	QString text;
	QStringList codes;
	bool failed = false;
	bool unreadable = false;
};

Result recognize(const QByteArray &data, bool withText = true);
bool copy(const QString &value);
// A QR code for this text, one pixel for each of its squares, with nothing around it.
QImage code(const QString &text);

// Shows the camera and reports the QR codes it sees, on the main thread, until destroyed.
class Camera final {
public:
	struct Handlers {
		std::function<void(QImage)> picture;
		std::function<void(QStringList)> codes;
		std::function<void(bool denied)> failed;
	};
	explicit Camera(Handlers handlers);
	~Camera();

private:
	struct Session;
	std::unique_ptr<Session> _session;

};

}
