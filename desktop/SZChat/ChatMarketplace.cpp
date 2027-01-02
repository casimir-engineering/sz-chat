#include "ChatWindowState.h"
#include "ChatScreen.h"

#ifdef SZCHAT_WINDOWS_BITCHAT
ChatBitchat::Radio WindowsBitchatRadio();
#endif

#include <QtCore/QSettings>
#include <QtWidgets/QApplication>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QVBoxLayout>

using namespace ChatUi;

namespace {

const auto kBitchatPreference = QStringLiteral("marketplace/bitchat");

QString publicChatDisclosure() {
	return QObject::tr("Your nickname and messages are public. Nicknames are unverified. Other devices can save your messages or relay them beyond Bluetooth range.");
}

}

void ChatWindow::State::buildBitchat() {
	const auto saved = QSettings().value(kBitchatPreference).toString();
	bitchatInstalled = saved == u"enabled";
	bitchatWasInstalled = bitchatInstalled || saved == u"disabled";
	bitchatPage = panel(u"bitchatPage"_q);
	const auto box = new QVBoxLayout(bitchatPage);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	box->addWidget(label(tr("bitchat"), u"title"_q));
	bitchatStatus = label({}, u"meta"_q, true);
	bitchatStatus->setAccessibleName(tr("Nearby chat status"));
	box->addWidget(bitchatStatus);
	box->addWidget(label(publicChatDisclosure(), u"meta"_q, true));
	const auto actions = new QHBoxLayout();
	bitchatNickname = new QLineEdit();
	bitchatNickname->setPlaceholderText(tr("Nickname visible to nearby people"));
	bitchatNickname->setAccessibleName(tr("Public nickname"));
	bitchatNickname->setMaxLength(32);
	actions->addWidget(bitchatNickname, 1);
	bitchatJoin = button(tr("Join"), u"bitchatJoin"_q, u"primary"_q);
	actions->addWidget(bitchatJoin);
	bitchatLeave = button(tr("Leave"), u"bitchatLeave"_q);
	actions->addWidget(bitchatLeave);
	box->addLayout(actions);
	bitchatHistory = new QListWidget();
	bitchatHistory->setAccessibleName(tr("Nearby public messages"));
	bitchatHistory->setWordWrap(true);
	box->addWidget(bitchatHistory, 1);
	const auto compose = new QHBoxLayout();
	bitchatDraft = new QPlainTextEdit();
	bitchatDraft->setPlaceholderText(tr("Public nearby message"));
	bitchatDraft->setAccessibleName(tr("Public nearby message"));
	bitchatDraft->setMaximumHeight(st::button * 2);
	compose->addWidget(bitchatDraft, 1);
	bitchatSend = button(tr("Send"), u"bitchatSend"_q, u"primary"_q);
	compose->addWidget(bitchatSend, 0, Qt::AlignBottom);
	box->addLayout(compose);
	pages->addWidget(bitchatPage);

	auto radio = ChatBitchat::Radio();
#ifdef SZCHAT_MAC_BITCHAT
	radio = MacBitchatRadio();
#elif defined(SZCHAT_WINDOWS_BITCHAT)
	radio = WindowsBitchatRadio();
#endif
	const auto client = QPointer<FriendsClient>(host);
	bitchat = std::make_unique<ChatBitchat>([client](QString type, QJsonObject fields) {
		return client && client->isReady() ? client->send(type, std::move(fields)) : QString();
	}, std::move(radio), [this] { renderBitchat(); }, [this](QString accepted) {
		if (bitchatDraft->toPlainText() == accepted) bitchatDraft->clear();
	}, [this] { return bitchatForeground(); });
	connect(host, &FriendsClient::reply, bitchat.get(), &ChatBitchat::reply);
	connect(host, &FriendsClient::closing, this, [this] {
		bitchatCapability = false;
		refreshBitchatContext();
	});
	connect(bitchatJoin, &QPushButton::clicked, this, [this] { bitchat->join(bitchatNickname->text().trimmed()); });
	connect(bitchatLeave, &QPushButton::clicked, this, [this] { bitchat->leave(); });
	connect(bitchatSend, &QPushButton::clicked, this, [this] { bitchat->send(bitchatDraft->toPlainText()); });
	connect(bitchatNickname, &QLineEdit::textChanged, this, &State::renderBitchat);
	connect(bitchatDraft, &QPlainTextEdit::textChanged, this, &State::renderBitchat);
	renderBitchat();
}

bool ChatWindow::State::bitchatForeground() const {
	return bitchatInstalled && pages->currentWidget() == bitchatPage
		&& w->isVisible() && !w->isMinimized() && QApplication::activeWindow() == w
		&& qApp->applicationState() == Qt::ApplicationActive && !ChatScreen::away()
		&& !relayPausedForCall && !QApplication::activeModalWidget();
}

void ChatWindow::State::refreshBitchatContext() {
	if (bitchat) {
		bitchat->setContext(
			bitchatCapability && online && !account.isEmpty() && obj(inbox, "removed").isEmpty(),
			bitchatForeground());
	}
}

void ChatWindow::State::renderBitchat() {
	const auto joined = bitchat->joined();
	const auto joining = bitchat->joining();
	const auto supported = bitchat->supported();
	const auto permission = supported && bitchat->mayRequest();
	QString status;
	if (!supported) status = tr("Nearby Bluetooth chat is unavailable.");
	else if (!permission) status = tr("Bluetooth access is unavailable for nearby chat.");
	else if (const auto error = bitchat->error(); !error.isEmpty()) status = error;
	else if (joining) status = tr("Joining nearby chat…");
	else if (joined && !bitchat->peers()) status = tr("Waiting for nearby devices…");
	else if (joined) status = tr("%n nearby connection(s)", nullptr, bitchat->peers());
	else status = tr("Join when you’re ready to share your public nickname.");
	bitchatStatus->setText(status);
	bitchatJoin->setAccessibleDescription(status);
	bitchatNickname->setVisible(supported && !joined);
	bitchatNickname->setEnabled(!joining);
	bitchatJoin->setVisible(!joined && !joining);
	bitchatJoin->setEnabled(permission && bitchat->foreground() && ChatBitchat::valid(bitchatNickname->text().trimmed(), 32));
	bitchatLeave->setVisible(joined || joining);
	bitchatDraft->setVisible(joined);
	bitchatSend->setVisible(joined);
	bitchatSend->setEnabled(joined && bitchat->peers() && !bitchat->sending() && ChatBitchat::valid(bitchatDraft->toPlainText(), 96, true));
	const auto &lines = bitchat->lines();
	bitchatHistory->setVisible(supported || !lines.isEmpty());
	const auto last = lines.isEmpty() ? QString() : lines.last().id;
	if (last == lastBitchatLine) return;
	lastBitchatLine = last;
	const auto bar = bitchatHistory->verticalScrollBar();
	const auto scroll = bar->value();
	const auto atEnd = scroll == bar->maximum();
	bitchatHistory->clear();
	for (const auto &line : lines) {
		const auto name = line.mine ? tr("You") : tr("Peer nickname: %1").arg(line.nickname);
		bitchatHistory->addItem(name + u"\n"_q + line.text);
	}
	if (atEnd) bitchatHistory->scrollToBottom();
	else bar->setValue(scroll);
}

void ChatWindow::State::discardBitchatDraft(bool accountChanged) {
	bitchat->leave(accountChanged);
	bitchatDraft->clear();
	if (accountChanged) bitchatNickname->setText({});
}

void ChatWindow::State::setBitchatInstalled(bool installed) {
	if (bitchatInstalled == installed) return;
	bitchatInstalled = installed;
	bitchatWasInstalled = true;
	if (!installed) discardBitchatDraft();
	QSettings().setValue(kBitchatPreference, installed ? u"enabled"_q : u"disabled"_q);
	if (!installed && pages->currentWidget() == bitchatPage) chooseFolder();
	else updateTabs();
}

void ChatWindow::State::openMarketplace(QWidget *parent) {
	const auto popup = new QDialog(parent);
	popup->setObjectName(u"pluginMarketplace"_q);
	popup->setWindowTitle(tr("Plugins"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setMinimumWidth(st::sideWidth);
	const auto layout = new QVBoxLayout(popup);
	layout->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	layout->setSpacing(st::inset);
	const auto views = new QStackedWidget();
	layout->addWidget(views);
	const auto catalog = panel();
	views->addWidget(catalog);
	const auto entries = new QVBoxLayout(catalog);
	entries->setContentsMargins(0, 0, 0, 0);
	entries->setSpacing(st::inset);
	const auto entry = button(tr("bitchat"), u"bitchatPlugin"_q);
	entry->setIcon(QIcon(QStringLiteral(":/szchat/bitchat.png")));
	entries->addWidget(entry);
	const auto status = label({}, u"meta"_q, true);
	entries->addWidget(status);
	if (online && !plugin.apps.isEmpty()) {
		const auto linked = button(tr("Linked apps"), u"marketplaceLinkedApps"_q);
		entries->addWidget(linked);
		connect(linked, &QPushButton::clicked, popup, [this, popup, settings = QPointer<QWidget>(parent)] {
			connect(popup, &QObject::destroyed, this, [this, settings] {
				if (!settings || dialog.data() != settings.data()) return;
				for (const auto &entry : settingsTable()) {
					if (entry.place == SettingsPlace::Apps && entry.at.isEmpty()) return openSetting(entry);
				}
			}, Qt::QueuedConnection);
			popup->accept();
		});
	}
	entries->addStretch();
	const auto detail = panel();
	views->addWidget(detail);
	const auto box = new QVBoxLayout(detail);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::inset);
	const auto back = button(tr("Back to Plugins"), u"pluginCatalogBack"_q);
	box->addWidget(back, 0, Qt::AlignLeading);
	box->addWidget(label(tr("bitchat"), u"title"_q));
	box->addWidget(label(publicChatDisclosure(), {}, true));
	box->addWidget(label(tr("This plugin does not share your SZ Chat account. Mesh relay has its own settings. Installation adds a tab on this computer."), {}, true));
	if (!bitchat->supported() || !bitchat->mayRequest()) box->addWidget(label(tr("Nearby Bluetooth chat is unavailable."), u"meta"_q, true));
	const auto install = button({}, u"bitchatInstall"_q);
	box->addWidget(install, 0, Qt::AlignLeading);
	box->addStretch();
	const auto update = [=, this] {
		if (bitchatInstalled) {
			status->setText(tr("Enabled on this computer"));
			install->setText(tr("Disable"));
			install->setAccessibleName(tr("Disable bitchat"));
		} else if (bitchatWasInstalled) {
			status->setText(tr("Disabled on this computer"));
			install->setText(tr("Enable"));
			install->setAccessibleName(tr("Enable bitchat"));
		} else {
			status->setText(tr("Public nearby chat"));
			install->setText(tr("Install"));
			install->setAccessibleName(tr("Install bitchat"));
		}
	};
	update();
	connect(entry, &QPushButton::clicked, popup, [=] { views->setCurrentWidget(detail); install->setFocus(); });
	connect(back, &QPushButton::clicked, popup, [=] { views->setCurrentWidget(catalog); entry->setFocus(); });
	connect(install, &QPushButton::clicked, popup, [=, this] { setBitchatInstalled(!bitchatInstalled); update(); });
	const auto done = button(tr("Done"), u"closePluginMarketplace"_q);
	layout->addWidget(done, 0, Qt::AlignTrailing);
	connect(done, &QPushButton::clicked, popup, &QDialog::accept);
	popup->show();
	entry->setFocus();
}
