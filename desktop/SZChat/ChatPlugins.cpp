#include "ChatWindowState.h"
#include "ChatAgent.h"
#include "ChatRows.h"
#include <QtCore/QSignalBlocker>
#include <QtWidgets/QScrollBar>
#include <QtWidgets/QTabBar>

using namespace ChatUi;

void ChatWindow::State::setupPlugins() {
	for (auto timer : { &plugin.refresh, &plugin.poll }) timer->setSingleShot(true);
	connect(&plugin.refresh, &QTimer::timeout, this, &State::refreshApps);
	connect(&plugin.poll, &QTimer::timeout, this, &State::refreshConnections);
	// After two minutes without a sign of life the dot must not stay green.
	connect(&plugin.look, &QTimer::timeout, this, &State::updateTabs);
	plugin.look.start(15000);
}

QString ChatWindow::State::sourceApp() const {
	return currentFolder.startsWith(u"app:"_q) ? currentFolder.mid(4) : QString();
}

bool ChatWindow::State::carrier(const QString &peer, bool linkedOnly) const {
	if (plugin.carriers.contains(peer)) return true;
	for (const auto value : plugin.apps) {
		const auto app=value.toObject();
		if (peer==str(app,"peer_id") && (!linkedOnly || flag(app,"linked"))) return true;
	}
	return false;
}

QJsonObject ChatWindow::State::linkedApp(const QString &app) const {
	for (const auto value : plugin.apps) {
		const auto row=value.toObject();
		if (str(row,"app_id")==app && flag(row,"linked")) return row;
	}
	return {};
}

// Chats, linked apps and enabled local plugins.
void ChatWindow::State::updateTabs() {
	struct Entry { QString key, text, source, name, link; Unread unread; };
	auto entries=QList<Entry>{{{},tr("Chats"),{},{},{}}};
	for (const auto value : plugin.apps) {
		const auto app=value.toObject();
		if (!flag(app,"linked")) continue;
		const auto key=str(app,"app_id");
		auto unread=Unread();
		for (const auto row : plugin.rows) {
			const auto ref=row[u"conversation_id"].toString();
			if (row[u"app"][u"id"].toString()==key && !kept.archived.contains(ref)) unread.add(row[u"unread_count"].toInt(),muted(ref));
		}
		// Other chats in the folders of this tab show nowhere else.
		auto counted=QSet<QString>();
		for (const auto value : folderState[u"folders"_q].toArray()) {
			if (tabOf(value[u"id"].toString())!=key) continue;
			for (const auto one : value[u"chat_ids"].toArray()) {
				const auto ref=one.toString();
				if (ref.startsWith(u"app:"_q) || counted.contains(ref) || kept.archived.contains(ref)) continue;
				counted.insert(ref);
				const auto chat=row(ref);
				if (ref.startsWith(u"group:"_q) ? str(chat,"state")==u"invited" : pending(chat)) continue;
				unread.add(chat[u"unread_count"].toInt(),muted(ref));
			}
		}
		const auto name=str(app,"name");
		entries.append({u"app:"_q+key,QString(name).replace(u'&',u"&&"_q),
			str(app,"source"),name,str(linkOf(key),"state"),unread});
	}
	if (bitchatInstalled) entries.append({ QString(kBitchatTab), tr("bitchat"), {}, tr("bitchat"), {} });
	const auto open = pages->currentWidget() == bitchatPage ? QString(kBitchatTab)
		: tabApp().isEmpty() ? QString() : u"app:"_q + tabApp();
	const QSignalBlocker block(appTabs);
	while (appTabs->count()>entries.size()) appTabs->removeTab(appTabs->count()-1);
	auto current=0;
	for (auto i=0; i<entries.size(); ++i) {
		const auto &entry=entries[i];
		if (i==appTabs->count()) appTabs->addTab({});
		if (appTabs->tabText(i)!=entry.text) appTabs->setTabText(i,entry.text);
		appTabs->setTabData(i,entry.key);
		appTabs->setTabIcon(i, entry.key == kBitchatTab ? QIcon(QStringLiteral(":/szchat/bitchat.png"))
			: entry.source.isEmpty() ? QIcon() : appIcon(entry.source,entry.name,entry.link));
		auto words=QStringList{entry.name}+entry.unread.words();
		if (!entry.link.isEmpty()) words.append(linkWords(entry.link));
		appTabs->setAccessibleTabName(i,entry.name.isEmpty() ? QString() : words.join(u", "_q));
		auto marks=static_cast<UnreadMarks*>(appTabs->tabButton(i,QTabBar::RightSide));
		if (entry.unread!=Unread()) {
			if (!marks) marks=new UnreadMarks();
			// The bar makes room for it again only when told, and then hides the one it had.
			if (marks->setUnread(entry.unread,palette)) {
				appTabs->setTabButton(i,QTabBar::RightSide,marks);
				marks->show();
			}
		} else if (marks) {
			appTabs->setTabButton(i,QTabBar::RightSide,nullptr);
			marks->deleteLater();
		}
		if (entry.key==open) current=i;
	}
	if (!current && !sourceApp().isEmpty()) currentFolder.clear();
	appTabs->setCurrentIndex(current);
	appTabs->setVisible(entries.size()>1);
	refreshLink();
}

void ChatWindow::State::refreshApps() {
	if (!plugin.enabled || !online || !obj(inbox,"removed").isEmpty()) return;
	const auto req=host->send(u"plugin_apps"_q);
	plugin.appsRequest=req;
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		if (req!=plugin.appsRequest) return;
		const auto first=!std::exchange(plugin.known,true);
		if (!ok) {
			if (first) refreshList();
			return;
		}
		const auto list=result["apps"].toArray();
		if (list!=plugin.apps) {
			const auto without=withoutAi(id);
			for (const auto value : list) {
				if (withoutAi(value.toObject()) && !withoutAi(linkedApp(value[u"app_id"].toString()))) ++translation.closed;
			}
			plugin.apps=list;
			if (withoutAi(id)!=without) refreshThread();
			else closeTranslating();
			if (agent) agent->dropShut();
			// The library says it too when a folder’s app is no longer linked.
			if (tabFolders && foldersKnown) loadFolders();
			for (const auto value : list) {
				// The chats carry the icon too, so a missing one here says nothing.
				const auto icon=value[u"icon"].toString();
				if (!icon.isEmpty()) setAppPicture(value[u"source"].toString(),icon);
			}
			refreshList();
			if (tabCode) tabCode();
			if (!reach.app.isEmpty() && linkedApp(reach.app).isEmpty() && dialog) dialog->reject();
			if (pages->currentWidget()==book.page) renderContacts();
		} else if (first) {
			refreshList();
		}
		if (plugin.awaited.ready) openConnectedApp();
	});
	refreshConnections();
}

void ChatWindow::State::connectApp(const QJsonObject &code) {
	const auto name=str(code,"name");
	const auto source=str(code,"source");
	if (!confirm(tr("Connect %1?").arg(name),
			tr("Its chats will appear in their own tab."),tr("Connect"))) return;
	send(u"plugin_connect"_q,code,[=,this](bool ok,QJsonObject) {
		if (!ok) return;
		plugin.awaited={source,{},{},false};
		for (const auto value : plugin.apps) {
			const auto app=value.toObject();
			if (flag(app,"linked")) plugin.awaited.known.insert(str(app,"app_id"));
		}
		plugin.connecting.insert(source);
		plugin.connections=QJsonArray{QJsonObject{{"source",source},{"name",name},{"status","requested"}}};
		search->clear();
		refreshList();
		refreshConnections();
	});
}

void ChatWindow::State::refreshConnections() {
	if (!plugin.extended || !online || !obj(inbox,"removed").isEmpty()) return;
	const auto req=host->send(u"plugin_connections"_q);
	plugin.connectionsRequest=req;
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		auto &p=plugin;
		if (!ok || req!=p.connectionsRequest) return;
		auto shown=QJsonArray();
		auto waiting=false;
		auto peers=QSet<QString>();
		const auto all=result["connections"].toArray();
		// Two servers of the same app have the same source. Only the newest code can still be under way: until it is through,
		// whoever is connected was connected before.
		auto open=QSet<QString>();
		auto newest=QHash<QString,QString>();
		for (const auto value : all) {
			const auto row=value.toObject();
			const auto source=str(row,"source");
			const auto app=str(row,"app_id");
			if (str(row,"status")!=u"connected") open.insert(source);
			else if (!newest.contains(source) || !p.awaited.known.contains(app) || p.awaited.known.contains(newest[source])) newest[source]=app;
		}
		for (const auto value : all) {
			const auto row=value.toObject();
			const auto source=str(row,"source");
			const auto status=str(row,"status");
			if (!str(row,"peer_id").isEmpty()) peers.insert(str(row,"peer_id"));
			if (status==u"requested" || status==u"accepted") {
				waiting=true;
				p.connecting.insert(source);
				shown.append(row);
			} else if ((status==u"expired" || status==u"refused") && p.connecting.contains(source)) {
				shown.append(row);
			} else if (status==u"connected" && !open.contains(source)) {
				p.connecting.remove(source);
				if (source==p.awaited.source && !p.awaited.ready) {
					p.awaited.ready=true;
					p.awaited.app=newest[source];
					p.refresh.start(0);
				}
			}
		}
		if (shown!=p.connections || peers!=p.carriers) {
			p.connections=shown;
			p.carriers=peers;
			refreshList();
		}
		if (waiting) p.poll.start(2000);
	});
}

void ChatWindow::State::openConnectedApp() {
	auto found=QString();
	for (const auto value : plugin.apps) {
		const auto app=value.toObject();
		const auto key=str(app,"app_id");
		if (!flag(app,"linked") || str(app,"source")!=plugin.awaited.source) continue;
		// Not in the list yet: another server of the same app isn’t what was connected now.
		if (key==plugin.awaited.app || (plugin.awaited.app.isEmpty() && !plugin.awaited.known.contains(key))) {
			found=key;
			break;
		}
	}
	if (found.isEmpty()) return;
	plugin.awaited={};
	const auto name=str(linkedApp(found),"name");
	// Don’t take a message away from someone who is typing it.
	if ((composer->hasFocus() && !composer->toPlainText().isEmpty())
			|| dialog || (!currentCall.isEmpty() && !compact)) {
		notify(tr("%1 is connected.").arg(name));
		return;
	}
	search->clear();
	chooseFolder(u"app:"_q+found);
}

QJsonObject ChatWindow::State::needOf(const QString &app) const {
	for (const auto value : inbox[u"needs_you"_q].toArray()) {
		if (value[u"app_id"].toString()==app) return value.toObject();
	}
	return {};
}

// A linked app needs the person, for example to sign in again. It stands above everything else until they did.
void ChatWindow::State::renderNeeds() {
	const auto here=tabApp();
	for (const auto value : inbox[u"needs_you"_q].toArray()) {
		const auto need=value.toObject();
		const auto app=str(need,"app_id");
		if (app.isEmpty() || (!here.isEmpty() && here!=app)) continue;
		const auto card=panel(u"need-"_q+app);
		card->setProperty("need",true);
		const auto box=new QVBoxLayout(card);
		box->setContentsMargins(st::margin,st::inset,st::margin,st::inset);
		box->setSpacing(st::gap);
		box->addWidget(ChatHide::personal(label(str(need,"title"),u"name"_q,true)));
		box->addWidget(ChatHide::personal(label(str(need,"text"),u"meta"_q,true)));
		const auto opens=!str(need,"chat").isEmpty();
		if (opens || flag(need,"can_tap")) {
			const auto more=control(u"answerNeed"_q,opens ? tr("Open") : tr("Ask my phone again"),
				[=,this] { answerNeed(app); },true);
			more->setEnabled(plugin.answering!=app);
			box->addWidget(more,0,Qt::AlignLeft);
		}
		rows->addWidget(card);
	}
}

void ChatWindow::State::answerNeed(const QString &app) {
	const auto need=needOf(app);
	if (need.isEmpty() || !online || plugin.answering==app) return;
	const auto chat=str(need,"chat");
	const auto live=chat.isEmpty() ? QJsonObject() : row(chat);
	if (!live.isEmpty()) open(chat,false,live);
	if (!flag(need,"can_tap")) return;
	// Once for each click: the other side acts on every one.
	plugin.answering=app;
	refreshList();
	const auto req=host->send(u"needs_you_tap"_q,{{"app_id",app},{"event_id",need["id"]}});
	callbacks.insert(req,[=,this](bool ok,QJsonObject error) {
		plugin.answering.clear();
		refreshList();
		if (!chat.isEmpty()) return;
		if (ok) notify(tr("Now look at your phone."));
		else if (str(error,"code")!=u"stale") notify(tr("Couldn’t ask your phone. Try again."));
	});
}

void ChatWindow::State::renderConnections() {
	for (const auto value : plugin.connections) {
		const auto row=value.toObject();
		const auto source=str(row,"source");
		const auto status=str(row,"status");
		const auto failed=status==u"expired" || status==u"refused";
		auto view=ChatRow{u"connection-"_q+source,str(row,"name"),
			failed ? tr("Couldn’t connect. Scan a new code.")
				: status==u"accepted" ? tr("Getting your chats…") : tr("Connecting…")};
		view.source=source;
		view.app=view.title;
		view.appOnly=true;
		const auto tile=rowButton(view,palette);
		tile->setAttribute(Qt::WA_TransparentForMouseEvents,!failed);
		tile->setFocusPolicy(failed ? Qt::StrongFocus : Qt::NoFocus);
		connect(tile,&QAbstractButton::clicked,this,[=,this] {
			plugin.connecting.remove(source);
			plugin.connections={};
			refreshList();
			scanCode();
		});
		rows->addWidget(tile);
	}
}

void ChatWindow::State::linkApp(QJsonObject app) {
	const auto key=str(app,"app_id");
	const auto linked=flag(app,"linked");
	const auto peer=str(app,"peer_id");
	const auto from=str(contact(peer),"title");
	if (!confirm(linked ? tr("Unlink %1?").arg(str(app,"name")) : tr("Link %1?").arg(str(app,"name")),
			linked ? tr("Its conversations disappear from SZ Chat on this device. Link it again to bring them back.")
			: tr("Its conversations will appear in SZ Chat, in their own tab.") + (from.isEmpty() ? QString() : u"\n"_q + tr("From %1").arg(from)),
			linked ? tr("Unlink") : tr("Link app"))) return;
	const auto req=host->send(u"plugin_link"_q,{{"app_id",key},{"linked",!linked}});
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		if (!ok) { notify(tr("Couldn’t update this app.")); return; }
		plugin.appsRequest.clear();
		plugin.known=true;
		plugin.apps=result["apps"].toArray();
		loadTranslation();
		if (!grouped && (id==peer || (linked && (id.startsWith(u"app:"_q+key+u":"_q) || id.startsWith(u"request:"_q+key+u":"_q))))) closeConversation();
		if (!linked) chooseFolder(u"app:"_q+key);
		else refreshList();
	});
}

void ChatWindow::State::chooseFolder(const QString &folder) {
	if (folder == kBitchatTab) {
		if (!bitchatInstalled || pages->currentWidget() == bitchatPage) return;
		currentFolder.clear();
		chosen.refs.clear();
		closeConversation();
		pages->setCurrentWidget(bitchatPage);
		return;
	}
	if (pages->currentWidget() == bitchatPage) pages->setCurrentWidget(welcomePage);
	if (folder==currentFolder) return refreshList();
	currentFolder=folder;
	chosen.refs.clear();
	amongUnread.clear();
	askedOlder=0;
	olderFrom=-1;
	refreshList();
	list->verticalScrollBar()->setValue(0);
}
