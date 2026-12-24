#pragma once

#include <QtCore/QString>

#include <functional>

// Opens addresses that someone else sent. Nothing here loads them or looks them up.
namespace ChatLink {

// In the ordinary browser, also where another app would like to have the address.
bool browse(const QString &url);

struct Program {
	QString id, name, path;
};
// The program that opens such links on this Mac, by the name the system gives it. Empty if there is none, and for SZ Chat itself.
[[nodiscard]] Program program(const QString &url);
void open(const QString &url, const Program &program, std::function<void()> failed);

}
