// Notifications of the desktop, with buttons to answer a call, and a reply box where the desktop has one. What a click
// does travels as a random token that means something to this run of SZ Chat only, as on the Mac (MacCallAlerts.mm).
#include "WinApp.h"
#include "ChatPreview.h"
#include "ChatStyle.h"
#include "DesktopPch.h"
#include "LinuxSound.h"

#include <QtCore/QJsonObject>
#include <QtCore/QTemporaryDir>
#include <QtCore/QUrl>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusPendingCallWatcher>
#include <QtDBus/QDBusPendingReply>
#include <QtGui/QGuiApplication>
#include <QtWidgets/QApplication>

namespace {

const auto kService = u"org.freedesktop.Notifications"_q;
const auto kPath = u"/org/freedesktop/Notifications"_q;

WinAlerts::Handlers Handler;
std::unique_ptr<QTemporaryDir> Pictures;
QString Ringing;

struct Shown {
	uint number = 0; // 0 until the desktop has said it.
	int turn = 0;
};
QHash<QString, Shown> Active;
int Turns = 0;

QDBusMessage message(const QString &name, const QVariantList &with = {}) {
	auto result = QDBusMessage::createMethodCall(kService, kPath, kService, name);
	result.setArguments(with);
	return result;
}

QStringList can() {
	static const auto result = [] {
		const auto answer = QDBusConnection::sessionBus().call(message(u"GetCapabilities"_q), QDBus::Block, 3000);
		return answer.type() == QDBusMessage::ReplyMessage && !answer.arguments().isEmpty()
			? answer.arguments().front().toStringList() : QStringList();
	}();
	return result;
}

QString cleaned(QString text) {
	text.removeIf([](QChar c) { return c.unicode() < 0x20 && c != u'\n'; });
	return text;
}

void silence(const QString &token) {
	if (Ringing.isEmpty() || (!token.isEmpty() && Ringing != token)) return;
	Ringing.clear();
	LinuxSound::silence();
}

void forgetPicture(const QString &token) {
	if (Pictures) QFile::remove(Pictures->filePath(token + u".png"_q));
}

void close(uint number) {
	if (number) QDBusConnection::sessionBus().asyncCall(message(u"CloseNotification"_q, { number }));
}

// The photo that came, or who it is from.
QString picture(const QString &token, const QJsonObject &info) {
	const auto title = info.value("title").toString();
	if (info.value("private").toBool() || title.isEmpty() || !Pictures || !Pictures->isValid()) return {};
	const auto path = Pictures->filePath(token + u".png"_q);
	if (const auto photo = ChatPreview::thumbnail(info.value("photo").toString(), ChatPreview::kAlertPhoto); !photo.isNull()) {
		return photo.save(path, "PNG") ? path : QString();
	}
	ChatUi::Avatar avatar(info.value("avatar").toObject(), title, 96);
	if (info.value("channel").toBool()) avatar.setApp(u"!channel"_q, title, true);
	return avatar.grab().save(path, "PNG") ? path : QString();
}

class Clicks final : public QObject {
	Q_OBJECT
public:
	Clicks() : QObject(qApp) {
		const auto listen = [&](const char *name, const char *slot) {
			QDBusConnection::sessionBus().connect(kService, kPath, kService, QString::fromLatin1(name), this, slot);
		};
		listen("ActionInvoked", SLOT(clicked(uint,QString)));
		listen("NotificationReplied", SLOT(replied(uint,QString)));
		listen("NotificationClosed", SLOT(closed(uint,uint)));
		listen("ActivationToken", SLOT(allowed(uint,QString)));
	}

private Q_SLOTS:
	void clicked(uint number, QString action) {
		// The box for a reply is open now. The text comes later.
		if (action == u"inline-reply") return;
		if (number && number == _note) return Handler.action ? Handler.action({}, u"open"_q, {}) : void();
		act(number, action == u"default" ? u"open"_q : action, {});
	}
	void replied(uint number, QString text) { act(number, u"reply"_q, text); }
	void closed(uint number, uint why) {
		const auto token = find(number);
		if (token.isEmpty()) return;
		Active.remove(token);
		forgetPicture(token);
		// 2: the person took it away. Otherwise its time was over, and a call goes on ringing.
		if (why != 2) return;
		silence(token);
		if (Handler.action) Handler.action(token, u"dismiss"_q, {});
	}
	// With this the desktop lets the window come forward.
	void allowed(uint number, QString token) {
		if (number == _note || !find(number).isEmpty()) qputenv("XDG_ACTIVATION_TOKEN", token.toUtf8());
	}

private:
	static QString find(uint number) {
		if (number) for (auto i = Active.cbegin(); i != Active.cend(); ++i) if (i->number == number) return i.key();
		return {};
	}
	static void act(uint number, const QString &action, const QString &text) {
		const auto token = find(number);
		if (token.isEmpty() || !Handler.action) return;
		WinAlerts::withdraw(token);
		Handler.action(token, action, text);
	}

public:
	uint _note = 0;

};

Clicks *Listener = nullptr;

void send(const QString &title, const QString &body, const QStringList &actions, QVariantMap hints, uint instead,
		std::function<void(uint)> done) {
	hints.insert(u"desktop-entry"_q, QGuiApplication::desktopFileName());
	const auto text = can().contains(u"body-markup"_q) ? cleaned(body).toHtmlEscaped() : cleaned(body);
	const auto call = QDBusConnection::sessionBus().asyncCall(message(u"Notify"_q, { u"SZ Chat"_q, instead,
		QGuiApplication::desktopFileName(), cleaned(title), text, can().contains(u"actions"_q) ? actions : QStringList(), hints, -1 }));
	const auto watcher = new QDBusPendingCallWatcher(call, Listener);
	QObject::connect(watcher, &QDBusPendingCallWatcher::finished, watcher, [=] {
		watcher->deleteLater();
		const auto reply = QDBusPendingReply<uint>(*watcher);
		if (reply.isError()) qWarning("Unable to post a notification (%s).", qPrintable(reply.error().name()));
		done(reply.isError() ? 0 : reply.value());
	});
}

}

namespace WinAlerts {

void install(Handlers handlers) {
	Handler = std::move(handlers);
	Pictures = std::make_unique<QTemporaryDir>();
	Listener = new Clicks();
}

void post(const QString &token, const QJsonObject &info) {
	const auto update = info.value("update").toBool();
	if (Active.contains(token) != update) return;
	const auto call = info.value("kind") == "call";
	const auto sound = info.value("sound").toBool() && !update;
	const auto category = info.value("category").toString();
	const auto turn = ++Turns;
	const auto instead = Active.value(token).number;
	Active.insert(token, { instead, turn });
	if (call && sound) {
		Ringing = token;
		LinuxSound::ring();
	}
	// The call is already on the screen.
	if (call && Handler.watching()) return;
	auto actions = QStringList{ u"default"_q, QObject::tr("Open") };
	auto hints = QVariantMap{ { u"category"_q, call ? u"call.incoming"_q : u"im.received"_q } };
	if (call) {
		actions << u"answer"_q << QObject::tr("Answer") << u"decline"_q << QObject::tr("Decline");
		hints.insert(u"urgency"_q, QVariant::fromValue(uchar(2)));
	} else if (category == u"message" || category == u"read") {
		if (category == u"message" && can().contains(u"inline-reply"_q)) {
			actions << u"inline-reply"_q << QObject::tr("Reply");
			hints.insert(u"x-kde-reply-placeholder-text"_q, QObject::tr("Reply"));
			hints.insert(u"x-kde-reply-submit-button-text"_q, QObject::tr("Send"));
		}
		actions << u"markAsRead"_q << QObject::tr("Mark as read");
	}
	if (sound && !call) hints.insert(u"sound-name"_q, u"message-new-instant"_q);
	else hints.insert(u"suppress-sound"_q, true);
	if (const auto path = picture(token, info); !path.isEmpty()) hints.insert(u"image-path"_q, QUrl::fromLocalFile(path).toString());
	send(info.value("title").toString(), info.value("body").toString(), actions, hints, instead, [=](uint number) {
		const auto i = Active.find(token);
		// Taken back before the desktop had answered.
		if (i == Active.end()) return close(number);
		if (i->turn == turn || !i->number) i->number = number;
		if (!number && !call) Active.erase(i);
	});
}

void withdraw(const QString &token) {
	silence(token);
	if (!Active.contains(token)) return;
	close(Active.take(token).number);
	forgetPicture(token);
}

void note(const QString &title, const QString &body) {
	send(title, body, { u"default"_q, QObject::tr("Open") }, { { u"suppress-sound"_q, true } }, 0,
		[](uint number) { if (Listener) Listener->_note = number; });
}

void stop() {
	silence({});
	for (const auto &token : Active.keys()) withdraw(token);
	Handler = {};
	Pictures.reset();
}

}

#include "LinuxAlerts.moc"
