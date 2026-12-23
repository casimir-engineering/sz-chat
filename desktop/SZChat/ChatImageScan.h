#pragma once

#include <QByteArray>
#include <QStringList>

namespace ChatImageScan {

struct Result {
	QString text;
	QStringList codes;
	bool failed = false;
	bool unreadable = false;
};

Result recognize(const QByteArray &data);
bool copy(const QString &value);

}
