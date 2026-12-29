#include "WinFiles.h"

#include <QtCore/QBuffer>
#include <QtCore/QFile>
#include <QtCore/QProcess>
#include <QtCore/QStandardPaths>
#include <QtGui/QImageReader>

#include <algorithm>

using namespace Qt::StringLiterals;

namespace WinFiles {

QImage decode(const QByteArray &bytes, int side, bool checked) {
	auto buffer = QBuffer();
	buffer.setData(bytes);
	if (!buffer.open(QIODevice::ReadOnly)) return {};
	auto reader = QImageReader(&buffer);
	reader.setAutoTransform(true);
	const auto size = reader.size();
	if (checked && (size.isEmpty() || size.width() > 8192 || size.height() > 8192 || qint64(size.width()) * size.height() > 50000000)) return {};
	if (std::max(size.width(), size.height()) > side) reader.setScaledSize(size.scaled(side, side, Qt::KeepAspectRatio).expandedTo({ 1, 1 }));
	return reader.read();
}

// Nothing to note: a saved file can’t be run on Linux until the person allows it.
void mark(const QString &) {
}

QString model() {
	const auto word = [](const QString &name) {
		auto file = QFile(u"/sys/class/dmi/id/"_s + name);
		return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()).trimmed() : QString();
	};
	return (word(u"sys_vendor"_s) + u' ' + word(u"product_name"_s)).trimmed().left(64);
}

bool openSettings(QWidget *, const QString &target) {
	const auto page = target.startsWith(u"bluetooth"_s) ? 0 : target == u"wifi"_s ? 1 : target == u"notifications"_s ? 2 : 3;
	const QString gnome[] = { u"bluetooth"_s, u"wifi"_s, u"notifications"_s, u"network"_s };
	const QString kde[] = { u"kcm_bluetooth"_s, u"kcm_networkmanagement"_s, u"kcm_notifications"_s, u"kcm_networkmanagement"_s };
	const auto desktop = qEnvironmentVariable("XDG_CURRENT_DESKTOP").toUpper();
	const auto start = [](const QString &program, const QStringList &more) {
		const auto path = QStandardPaths::findExecutable(program);
		return !path.isEmpty() && QProcess::startDetached(path, more);
	};
	if (desktop.contains(u"KDE"_s) && (start(u"systemsettings"_s, { kde[page] }) || start(u"systemsettings5"_s, { kde[page] }))) return true;
	return start(u"gnome-control-center"_s, { gnome[page] }) || start(u"systemsettings"_s, { kde[page] })
		|| start(u"xfce4-settings-manager"_s, {}) || start(u"cinnamon-settings"_s, {});
}

}
