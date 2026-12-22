#ifndef SZCHAT_LOCAL_ONLY
#error "The synthetic UI probe must only be linked in a test build."
#endif

#include "ChatWindow.h"
#include "ChatPreview.h"
#include "tests/CallPanelProbe.h"
#include <QTemporaryFile>
#include "FriendsClient.h"
#include "TelegramUi.h"

#include <QAbstractButton>
#include <QApplication>
#include <QMenu>
#include <QStyle>
#include <QDir>
#include <QEventLoop>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QPlainTextEdit>
#include <QSettings>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <QTimer>
#include <QWidget>

namespace {

QHash<QString, QJsonObject> snapshots;
QHash<QString, QJsonObject> sent;

void check(bool ok, const QString &message) {
	if (!ok) {
		qCritical().noquote() << message;
		std::exit(1);
	}
}

void settle(int ms = 270) {
	auto loop = QEventLoop();
	QTimer::singleShot(ms, &loop, &QEventLoop::quit);
	loop.exec();
}

QJsonObject fixture(QString name) {
	const auto base = QFileInfo(QString::fromUtf8(__FILE__)).dir();
	auto f = QFile(base.filePath("../../stack/apps/pdf/portable/friends/fixtures/" + name + ".json"));
	check(f.open(QFile::ReadOnly), f.fileName());
	const auto result = QJsonDocument::fromJson(f.readAll()).object();
	check(!result.isEmpty(), name);
	return result;
}

void buildData() {
	const auto view = [](QString name) {
		return fixture("snapshots/" + name)["data"].toObject();
	};
	snapshots["list"] = view("list");
	snapshots["profile"] = view("profile-links");
	snapshots["nearby"] = view("nearby-found");
	snapshots["conversation"] = view("conversation-mei");
	auto rows = snapshots["list"]["rows"].toArray();
	auto lena = rows.first().toObject();
	lena["request_direction"] = "incoming";
	rows.replace(0, lena);
	snapshots["list"]["rows"] = rows;
	auto people = snapshots["nearby"]["people"].toArray();
	people.removeAt(1);
	snapshots["nearby"]["people"] = people;
	const auto group = QJsonObject{
		{"group_id", "ef29b1bd91e24553eda016bd57128360"},
		{"title", "Saturday hike"},
		{"state", "active"},
		{"preview", "Meet at the station at 9?"},
		{"member_count", 15},
		{"joined_count", 14},
		{"can_send", true},
		{"distribution", "owner"},
		{"is_creator", true},
		{"creator_name", "You"}
	};
	snapshots["groups"] = {{"groups", QJsonArray{group}}};
	snapshots["group_conversation"] = group;
	snapshots["group_conversation"]["messages"] = QJsonArray{QJsonObject{
		{"sender", "Mei Lin"},
		{"text", group["preview"]},
		{"state", "received"},
		{"outgoing", false},
		{"message_id", "504c11bba62be194c952ed1529818361"}
	}};
}

}

struct FriendsClient::Session {};
FriendsClient::FriendsClient(QObject *parent) : QObject(parent) {}
FriendsClient::~FriendsClient() = default;

void FriendsClient::start() {
	auto welcome = fixture("frames/welcome");
	auto caps = welcome["capabilities"].toArray();
	caps.append("groups");
	caps.append("groups.owner");
	welcome["capabilities"] = caps;
	Q_EMIT ready(welcome);
}

void FriendsClient::stop() {}
bool FriendsClient::isReady() const { return true; }
void FriendsClient::unsubscribe(const QString &) {}

QString FriendsClient::send(const QString &type, QJsonObject fields) {
	const auto id = QString::number(++_counter);
	sent[type] = fields;
	QTimer::singleShot(0, this, [=,this] {
		Q_EMIT reply(id, true, {}, {});
	});
	return id;
}

QString FriendsClient::subscribe(const QString &view, QJsonObject) {
	const auto id = QString::number(++_counter);
	QTimer::singleShot(0, this, [=,this] {
		Q_EMIT snapshot(id, view, snapshots[view]);
		Q_EMIT reply(id, true, {{"subscription",id}}, {});
	});
	return id;
}

int main(int argc, char **argv) {
	qputenv("QT_QPA_PLATFORM", "offscreen");
	auto app = QApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	auto temp = QTemporaryDir();
	check(temp.isValid(), "Temporary directory");
	QSettings::setDefaultFormat(QSettings::IniFormat);
	QSettings::setPath(QSettings::IniFormat,QSettings::UserScope,temp.path());
	app.setApplicationName("SZ Chat Probe");
	app.setOrganizationName("SZ Chat Tests");
	QApplication::setEffectEnabled(Qt::UI_General,true);
	QApplication::setEffectEnabled(Qt::UI_AnimateMenu,true);
	const auto output = QDir(argc > 1 ? QString::fromLocal8Bit(argv[1]) : temp.path());
	check(output.mkpath("."), "Output directory");
	buildData();
	check(TelegramUi::color(true, "msgOutBg", {}) == QColor("#2b5278"), "Night theme");
	for (const auto &name : { "send", "attach", "menu", "search", "group", "sun", "moon", "user" }) {
		const auto img = TelegramUi::icon(name, Qt::blue).pixmap(24, 24).toImage();
		check(!img.isNull() && img.pixelColor(0,0).alpha() == 0, "Icon mask");
		auto paint = 0;
		for (auto y = 0; y != img.height(); ++y) {
			for (auto x = 0; x != img.width(); ++x) {
				if (img.pixelColor(x,y).alpha() > 100) ++paint;
			}
		}
		check(paint > 10 && paint < img.width() * img.height() * .85, name);
	}
	check(TelegramUi::unread(7) == "7", "Counter");
	check(!TelegramUi::sunsetCity().isEmpty(), "Sunset city");
	check(!TelegramUi::sunsetAt(1718942400000LL, 22.54, 114.06), "Shenzhen noon");
	check(TelegramUi::sunsetAt(1718985600000LL, 22.54, 114.06), "Shenzhen midnight");
	auto client = FriendsClient();
	auto window = ChatWindow(&client);
	window.show();
	client.start();
	settle();
	const auto capture = [&](QString name) {
		const auto image = window.grab();
		check(image.save(output.filePath("desktop-" + name + ".png")), name);
	};
	const auto click = [&](QString name) {
		for (auto b : window.findChildren<QAbstractButton*>(name)) {
			if (b->isVisible() && b->isEnabled()) {
				b->click();
				return;
			}
		}
		for (auto b : window.findChildren<QAbstractButton*>()) {
			if (b->isVisible()) qWarning()<<b->objectName()<<b->text();
		}
		check(false, "Missing " + name);
	};
	capture("list");
	click("chat-c_mei");
	settle();
	capture("chat");
	auto edit = window.findChild<QPlainTextEdit*>("composer");
	check(edit && edit->isEnabled(), "Enabled composer");
	edit->setPlainText("Synthetic reply");
	click("send");
	settle();
	check(sent["send_message"]["conversation_id"] == "c_mei", "Send target");
	click("theme");
	settle(50);
	auto menu = window.findChild<QMenu*>();
	check(menu && menu->actions().size()==4,"Display modes");
	menu->actions()[2]->trigger();
	menu->close();
	settle();
	capture("night");
	click("nearby");
	settle(55);
	if (TelegramUi::motionEnabled()) {
		check(window.findChild<QWidget*>("szchatSlide")!=nullptr,"Animated tab");
	}
	settle();
	check(!window.findChild<QWidget*>("szchatSlide"), "Animation cleanup");
	capture("nearby");
	click("accept_request-c_lena");
	settle();
	check(sent["accept_request"]["conversation_id"] == "c_lena", "Accept ID");
	click("groups");
	click("chats");
	click("groups");
	settle();
	click("group-ef29b1bd91e24553eda016bd57128360");
	settle();
	capture("group");
	window.resize(window.minimumSize());
	settle();
	capture("compact");
	const auto dir = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation)
		+ "/SZChat-Local/Friends/Downloads";
	check(QDir().mkpath(dir), "Private fixture directory");
	auto note = QTemporaryFile(dir + "/test-XXXXXX.txt");
	check(note.open() && note.write("<b>Sample</b>") == 13, "Preview fixture");
	note.close();
	auto outside = QFile(temp.filePath("other.txt"));
	check(outside.open(QFile::WriteOnly) && outside.write("other") == 5, "Other text");
	outside.close();
	check(!ChatPreview::show(&window, outside.fileName()), "Outside profile");
	const auto link = note.fileName() + ".link.txt";
	check(QFile::link(outside.fileName(), link), "Link fixture");
	check(!ChatPreview::show(&window, link), "Linked file");
	QFile::remove(link);
	auto photo = QTemporaryFile(dir + "/test-XXXXXX.png");
	auto sample = QImage(24, 20, QImage::Format_RGB32);
	sample.fill(Qt::green);
	check(photo.open() && sample.save(&photo, "PNG"), "Photo fixture");
	photo.close();
	check(ChatPreview::show(&window, photo.fileName()), "Preview image");
	auto preview = window.findChild<QWidget*>("filePreview");
	check(preview, "Photo dialog");
	preview->close();
	settle();
	snapshots["conversation"]["items"] = QJsonArray{QJsonObject{
		{"kind","transfer"}, {"state","received"}, {"direction","in"},
		{"item_id","t-test"}, {"transfer_id","t-test"},
		{"file", QJsonObject{{"name","note.txt"}}},
		{"actions", QJsonArray{QJsonObject{{"action","open_file"},{"path",note.fileName()}}}}
	}};
	click("chats");
	settle();
	click("chat-c_mei");
	settle();
	click("open_file");
	settle();
	preview = window.findChild<QWidget*>("filePreview");
	check(preview && preview->isVisible(), "Preview from a received message");
	preview->close();
	runCallPanelProbe(output);
	qInfo() << "Desktop UI probe passed";
}
