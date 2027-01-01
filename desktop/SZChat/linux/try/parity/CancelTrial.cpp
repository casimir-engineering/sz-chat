// Private fixture linked against the Linux candidate's production Qt widget objects.
#include <QtCore>
#include <QtGui>
#include <QtWidgets>

#define private public
#include "ChatWindowState.h"
#undef private

#include <cstdio>
#include <unistd.h>

namespace {

const QColor previewColor(28, 97, 182);
const QString conversation = QStringLiteral("app:synthetic:media");
const QString subscription = QStringLiteral("synthetic-local");
QStringList cancellations;

void settle() {
	QEventLoop loop;
	QTimer::singleShot(120, &loop, &QEventLoop::quit);
	loop.exec();
}

void click(QWidget &widget, QPoint point) {
	const QPointF local(point), global(widget.mapToGlobal(point));
	QMouseEvent press(QEvent::MouseButtonPress, local, global,
		Qt::LeftButton, Qt::LeftButton, Qt::NoModifier);
	QApplication::sendEvent(&widget, &press);
	QMouseEvent release(QEvent::MouseButtonRelease, local, global,
		Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
	QApplication::sendEvent(&widget, &release);
	settle();
}

bool space(QWidget &widget) {
	widget.window()->activateWindow();
	widget.setFocus(Qt::TabFocusReason);
	settle();
	if (!widget.hasFocus()) return false;
	for (const auto type : {QEvent::KeyPress, QEvent::KeyRelease}) {
		QKeyEvent event(type, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
		QApplication::sendEvent(&widget, &event);
	}
	settle();
	return true;
}

bool privateEnvironment() {
	const auto root = qEnvironmentVariable("SZCHAT_LINUX_QT_FIXTURE");
	const auto interfaces = QDir("/sys/class/net").entryList(QDir::AllEntries | QDir::NoDotAndDotDot);
	return ::geteuid() == 1000 && QFileInfo("/.dockerenv").isFile()
		&& interfaces == QStringList{QStringLiteral("lo")}
		&& root == "/tmp/sz-smoke/cancel" && QFileInfo(root).canonicalFilePath() == root
		&& qEnvironmentVariable("HOME") == root + "/home"
		&& qEnvironmentVariable("XDG_DATA_HOME") == root + "/data"
		&& qEnvironmentVariable("QT_QPA_PLATFORM") == "xcb";
}

} // namespace

QString captureLinuxTrialRequest(const QString &type, const QJsonObject &fields) {
	if (type == "cancel_transfer") cancellations.append(fields.value("transfer_id").toString());
	static int sequence = 0;
	return QString::number(++sequence);
}

int main(int argc, char **argv) {
	if (argc != 1 || !privateEnvironment()) return 2;
	QApplication app(argc, argv);
	if (app.platformName() != "xcb") return 2;
	app.setApplicationName("SZ Chat Linux Cancel Trial");
	app.setOrganizationName("SZ Chat Linux Cancel Trial");
	const auto root = qEnvironmentVariable("SZCHAT_LINUX_QT_FIXTURE");
	const auto data = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
	if (QFileInfo(data).canonicalFilePath() != root + "/data") return 2;
	QSettings::setDefaultFormat(QSettings::IniFormat);
	QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, root + "/config");
	QSettings::setPath(QSettings::IniFormat, QSettings::SystemScope, root + "/config");
	QSettings().setValue("alerts/sound", false);
	QSettings().setValue("alerts/calls", false);
	QSettings().setValue("alerts/badge", false);

	const auto folder = data + "/SZChat/Friends/thumbnails";
	if (!QDir().mkpath(folder)) return 2;
	const auto preview = folder + "/preview.png";
	QImage bitmap(128, 96, QImage::Format_RGB32);
	bitmap.fill(previewColor);
	if (!bitmap.save(preview)) return 2;

	FriendsClient client; // The request adapter never starts a helper.
	ChatWindow window(&client);
	auto &state = *window._state;
	state.online = true;
	window.resize(1000, 780);
	window.show();
	settle();
	const QJsonObject header{{"title", "Synthetic media"}};
	const auto check = [&](bool rtl, bool keyboard, const QString &id) {
		window.setLayoutDirection(rtl ? Qt::RightToLeft : Qt::LeftToRight);
		state.showThread(conversation, false, header);
		state.chatToken = subscription;
		const QJsonObject item{
			{"kind", "transfer"}, {"direction", "in"}, {"media", "photo"}, {"sticker", rtl},
			{"sender", "Synthetic peer"}, {"item_id", id}, {"transfer_id", id}, {"state", "receiving"},
			{"file", QJsonObject{{"name", "preview.png"}}},
			{"thumbnail", QJsonObject{{"width", 128}, {"height", 96}, {"path", preview}}},
			{"progress", QJsonObject{{"determinate", true}, {"fraction", 0.45}}},
			{"actions", QJsonArray{QJsonObject{{"action", "cancel_transfer"}, {"label", "Cancel"}}}},
		};
		Q_EMIT client.snapshot(subscription, "conversation", {
			{"conversation_id", conversation}, {"header", header}, {"state", "active"},
			{"items", QJsonArray{item}},
		});
		settle();
		QPointer<QAbstractButton> picture;
		for (auto *button : window.findChildren<QAbstractButton *>("messagePicture")) {
			if (button->isVisible()) { picture = button; break; }
		}
		if (!picture || picture->isRightToLeft() != rtl) return false;
		const auto frame = picture->grab().toImage();
		if (frame.isNull() || frame.size() != picture->size()) return false;
		const auto center = picture->rect().center();
		const auto inset = std::min(24, std::min(picture->width(), picture->height()) / 3);
		const QPoint corner(rtl ? inset : picture->width() - inset, picture->height() - inset);
		const QPoint other(picture->width() - 1 - corner.x(), corner.y());
		if (frame.pixelColor(center) != previewColor || frame.pixelColor(corner) == previewColor
				|| frame.pixelColor(other) != previewColor) return false;
		cancellations.clear();
		if (keyboard) {
			if (!space(*picture)) return false;
		} else {
			click(*picture, center);
			if (!picture || !cancellations.isEmpty()) return false;
			click(*picture, corner);
		}
		return cancellations == QStringList{id};
	};
	if (!check(false, false, "left-to-right") || !check(true, false, "right-to-left")
			|| !check(false, true, "keyboard")) return 1;
	puts("Linux Qt Cancel center, corner, RTL and keyboard passed.");
	return 0;
}
