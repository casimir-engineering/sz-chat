#include "ChatWindowState.h"
#include <QtCore/QDateTime>
#include <QtCore/QSignalBlocker>
#include <QtWidgets/QApplication>
#include <QtWidgets/QScrollBar>
#include <algorithm>

using namespace ChatUi;

namespace {
QString stamp(const QJsonObject &row) {
	const auto d = QDateTime::fromMSecsSinceEpoch(row["timestamp_ms"].toInteger());
	return d.toString(d.date() == QDate::currentDate() ? u"HH:mm"_q : u"MMM d HH:mm"_q);
}

QString draftName(const QString &app, const QString &room) {
	return app + u"/"_q + room;
}
}

void ChatWindow::State::setupPlugins() {
	auto &p = plugin;
	for (auto timer : { &p.refresh, &p.find, &p.inChat }) timer->setSingleShot(true);
	connect(&p.refresh, &QTimer::timeout, this, &State::refreshApps);
	connect(&p.find, &QTimer::timeout, this, [this] { loadPluginThreads(); });
	connect(&p.inChat, &QTimer::timeout, this, [this] { pluginHistory(); });
	connect(search, &QLineEdit::textChanged, this, [this] {
		if (tab == 0 && !sourceApp().isEmpty()) plugin.find.start(140);
	});
	p.page = panel();
	p.page->setObjectName(u"pluginPage"_q);
	pages->addWidget(p.page);
	const auto box = new QVBoxLayout(p.page);
	box->setContentsMargins(0,0,0,0);
	box->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	header->setFixedHeight(st::header);
	const auto top = new QHBoxLayout(header);
	const auto back = iconButton(u"pluginBack"_q,tr("Back to conversations"),u"back"_q);
	connect(back, &QPushButton::clicked, this, [this] {
		resetPluginThread();
		refreshList();
	});
	top->addWidget(back);
	p.title = label({},u"title"_q);
	p.title->setMinimumWidth(60);
	top->addWidget(p.title,1);
	p.findText = new QLineEdit();
	p.findText->setObjectName(u"pluginSearch"_q);
	p.findText->setPlaceholderText(tr("Search this chat"));
	p.findText->setClearButtonEnabled(true);
	p.findText->setMaximumWidth(210);
	p.findText->setMaxLength(200);
	top->addWidget(p.findText);
	connect(p.findText,&QLineEdit::textChanged,this,[this] {
		plugin.inChat.start(140);
	});
	box->addWidget(header);
	p.history = scroll(u"pluginHistory"_q, &p.rows);
	p.rows->setContentsMargins(st::margin,st::inset,st::margin,st::inset);
	p.rows->setSpacing(st::unit);
	p.rows->setAlignment(Qt::AlignBottom);
	box->addWidget(p.history,1);
	const auto bar = panel(u"composerBar"_q);
	const auto input = new QHBoxLayout(bar);
	p.edit = new Composer();
	p.edit->setObjectName(u"pluginComposer"_q);
	p.edit->setAccessibleName(tr("Reply in this chat"));
	p.edit->submit = [this] { sendPluginReply(); };
	input->addWidget(p.edit,1);
	p.send = iconButton(u"pluginSend"_q,tr("Send reply"),u"send"_q);
	connect(p.send,&QPushButton::clicked,this,&State::sendPluginReply);
	input->addWidget(p.send);
	box->addWidget(bar);
	connect(p.edit,&QPlainTextEdit::textChanged,this,[this] {
		if (plugin.app.isEmpty()) return;
		auto &draft = plugin.drafts[draftName(plugin.app,plugin.thread)];
		draft.text = plugin.edit->toPlainText();
		draft.nonce.clear();
	});
	connect(p.history->verticalScrollBar(),&QScrollBar::valueChanged,this,&State::markPluginRead);
	connect(qApp,&QGuiApplication::applicationStateChanged,this,[this](Qt::ApplicationState state) {
		if (state == Qt::ApplicationActive) markPluginRead();
	});
	connect(pages,&QStackedWidget::currentChanged,this,[this] {
		if (!plugin.thread.isEmpty() && pages->currentWidget()!=plugin.page) resetPluginThread();
	});
}

void ChatWindow::State::resetPluginThread() {
	auto &p=plugin;
	p.inChat.stop();
	p.historyRequest.clear();
	p.thread.clear();
	p.app.clear();
	p.target.clear();
	p.replyable=false;
	p.messages={};
	p.edit->clear();
	p.title->clear();
	const QSignalBlocker guard(p.findText);
	p.findText->clear();
	clear(p.rows);
	if (pages->currentWidget()==p.page) pages->setCurrentWidget(welcomePage);
}

QString ChatWindow::State::sourceApp() const {
	return currentFolder.startsWith(u"app:"_q) ? currentFolder.mid(4) : QString();
}

bool ChatWindow::State::carrier(const QString &peer, bool linkedOnly) const {
	for (const auto value : plugin.apps) {
		const auto app=value.toObject();
		if (peer==str(app,"peer_id") && (!linkedOnly || flag(app,"linked"))) return true;
	}
	return false;
}

void ChatWindow::State::updateFolderChoices() {
	const QSignalBlocker block(folderFilter);
	folderFilter->clear();
	folderFilter->addItem(tr("All chats"),QString());
	for (const auto value : folderState[u"folders"_q].toArray()) {
		const auto row=value.toObject();
		folderFilter->addItem(str(row,"name"),str(row,"id"));
	}
	for (const auto value : plugin.apps) {
		const auto app=value.toObject();
		if (!flag(app,"linked")) continue;
		const auto unread=app["unread"].toInt();
		folderFilter->addItem(str(app,"name")+(unread ? tr(" (%1)").arg(unread) : QString()),
			u"app:"_q+str(app,"app_id"));
	}
	const auto index=folderFilter->findData(currentFolder);
	folderFilter->setCurrentIndex(qMax(0,index));
	if (index<0) {
		if (!sourceApp().isEmpty()) resetPluginThread();
		currentFolder.clear();
	}
	folderFilter->setVisible(supportsFolders && tab==0);
}

void ChatWindow::State::refreshApps() {
	if (!plugin.enabled || !online) return;
	const auto req=host->send(u"plugin_apps"_q);
	plugin.appsRequest=req;
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		if (!ok || req!=plugin.appsRequest) return;
		const auto list=result["apps"].toArray();
		if (list!=plugin.apps) {
			plugin.apps=list;
			updateFolderChoices();
			refreshList();
		}
		if (!sourceApp().isEmpty()) loadPluginThreads();
		if (!plugin.thread.isEmpty()) pluginHistory();
	});
}

void ChatWindow::State::linkApp(QJsonObject app) {
	const auto key=str(app,"app_id");
	const auto linked=flag(app,"linked");
	const auto peer=str(app,"peer_id");
	if (!confirm(linked ? tr("Unlink %1?").arg(str(app,"name")) : tr("Link %1?").arg(str(app,"name")),
			linked ? tr("Remove this app folder. Its messages stay in the original chat.")
			: tr("Source: %1\nVia: %2\nReplies go through this contact to the original app.")
				.arg(str(app,"source"),str(contact(peer),"title")),
			linked ? tr("Unlink") : tr("Link app"))) return;
	const auto req=host->send(u"plugin_link"_q,{{"app_id",key},{"linked",!linked}});
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		if (!ok) { notify(tr("Couldn’t update this app.")); return; }
		plugin.appsRequest.clear();
		plugin.apps=result["apps"].toArray();
		if (!linked) currentFolder=u"app:"_q+key;
		if (!grouped && id==peer) closeConversation();
		updateFolderChoices();
		chooseFolder();
	});
}

void ChatWindow::State::chooseFolder() {
	const auto wasApp=!sourceApp().isEmpty();
	currentFolder=folderFilter->currentData().toString();
	plugin.threads={};
	plugin.more=false;
	plugin.listRequest.clear();
	if (wasApp || !sourceApp().isEmpty()) {
		resetPluginThread();
		search->clear();
		search->setPlaceholderText(sourceApp().isEmpty() ? tr("Search chats") : tr("Search chats and messages"));
		if (!sourceApp().isEmpty()) {
			closeConversation();
			loadPluginThreads();
		}
	}
	refreshList();
}

void ChatWindow::State::loadPluginThreads(bool more) {
	const auto app=sourceApp();
	if (app.isEmpty() || !online) return;
	const auto term=search->text().trimmed();
	const auto req=host->send(u"plugin_threads"_q,{{"app_id",app},{"query",term},
		{"offset",more ? int(plugin.threads.size()) : 0}});
	plugin.listRequest=req;
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		if (req!=plugin.listRequest || app!=sourceApp() || term!=search->text().trimmed()) return;
		plugin.listRequest.clear();
		if (!ok) { notify(tr("Couldn’t load conversations.")); return; }
		if (!more) plugin.threads={};
		for (const auto row : result["threads"].toArray()) plugin.threads.append(row);
		plugin.more=flag(result,"more");
		plugin.filter=term;
		refreshList();
	});
}

void ChatWindow::State::renderPluginThreads() {
	for (const auto value : plugin.threads) {
		const auto row=value.toObject();
		const auto key=str(row,"thread_id");
		const auto title=str(row,"title");
		const auto sender=str(row,"sender");
		const auto prefix=flag(row,"outgoing") ? tr("You") : sender!=title ? sender : QString();
		const auto summary=(prefix.isEmpty()?QString():prefix+u": "_q)+str(row,"text").simplified();
		const auto tile=rowButton({u"pluginThread-"_q+key,title,summary,stamp(row),
			QJsonObject{{"initials",title.left(1).toUpper()}},{},row["unread"].toInt()>0,
			key==plugin.thread && plugin.app==sourceApp(),false},palette);
		connect(tile,&QAbstractButton::clicked,this,[=,this] { openPlugin(row); });
		rows->addWidget(tile);
	}
	if (plugin.more) rows->addWidget(control(u"pluginNext"_q,tr("More conversations"),[this] {loadPluginThreads(true);}));
	if (plugin.threads.isEmpty() && plugin.listRequest.isEmpty() && !plugin.find.isActive()) {
		rows->addWidget(label(tr("No matching conversations"), u"section"_q, true));
	}
}

void ChatWindow::State::openPlugin(QJsonObject row) {
	const auto app=sourceApp();
	if (app.isEmpty() || !online || (!currentCall.isEmpty() && !compact)) return;
	resetPluginThread();
	closeConversation();
	auto &p=plugin;
	p.app=app;
	p.thread=str(row,"thread_id");
	p.name=str(row,"title");
	p.title->setText(p.name);
	p.title->setToolTip(p.name);
	p.edit->setReadOnly(true);
	p.send->setEnabled(false);
	p.edit->setPlaceholderText(QString());
	const auto key=draftName(app,p.thread);
	if (p.drafts.contains(key)) {
		const QSignalBlocker block(p.edit);
		p.edit->setPlainText(p.drafts[key].text);
	}
	const QSignalBlocker block(p.findText);
	if (!str(row,"match_id").isEmpty() && !p.name.contains(p.filter,Qt::CaseInsensitive)) {
		p.findText->setText(p.filter);
	}
	pages->setCurrentWidget(p.page);
	pluginHistory();
	refreshList();
	p.edit->setFocus();
}

void ChatWindow::State::pluginHistory(bool older) {
	if (!online || plugin.thread.isEmpty()) return;
	const auto app=plugin.app;
	const auto room=plugin.thread;
	const auto term=plugin.findText->text().trimmed();
	const auto before=older && !plugin.messages.isEmpty() ? plugin.messages.first().toObject()["seq"].toInteger() : 0;
	const auto req=host->send(u"plugin_history"_q,{{"app_id",app},{"thread_id",room},{"query",term},{"before",before}});
	plugin.historyRequest=req;
	callbacks.insert(req,[=,this](bool ok,QJsonObject result) {
		auto &p=plugin;
		if (p.historyRequest!=req || p.app!=app || p.thread!=room || term!=p.findText->text().trimmed()) return;
		p.historyRequest.clear();
		if (!ok) { p.edit->setReadOnly(true);p.send->setEnabled(false);notify(tr("This chat is unavailable."));return; }
		p.target=str(result,"event_id");
		p.replyable=flag(result,"can_reply");
		const auto busy=p.drafts.value(draftName(app,room)).sending;
		p.edit->setReadOnly(!p.replyable || busy);
		p.send->setEnabled(p.replyable && !busy);
		p.edit->setPlaceholderText(p.replyable ? tr("Write a reply") : tr("Replies unavailable for this chat"));
		auto items=result["messages"].toArray();
		if (!older && items==p.messages && !items.isEmpty()) return;
		if (older) for (const auto v : p.messages) items.append(v);
		p.messages=items;
		p.older=flag(result,"more");
		const auto scroll=p.history->verticalScrollBar();
		const auto distance=scroll->maximum()-scroll->value();
		clear(p.rows);
		if (p.older) p.rows->addWidget(control(u"pluginOlder"_q,tr("Earlier messages"),[this] {pluginHistory(true);}));
		if (items.isEmpty()) p.rows->addWidget(label(tr("No matching messages"), u"section"_q, true));
		const auto width=std::clamp(p.history->viewport()->width()*3/4,st::sideMin,st::messageLimit);
		for (const auto value : items) {
			const auto row=value.toObject();
			const auto mine=flag(row,"outgoing");
			auto status=stamp(row);
			if (mine) {
				const auto state=str(row,"status");
				status+=u" · "_q+(state==u"sent" ? tr("Sent") : state==u"submitted" ? tr("Submitted to app")
					: state==u"expired" ? tr("Reply expired") : state==u"failed" ? tr("Not sent") : tr("Queued"));
			}
			const auto data=QJsonObject{{"kind","message"},{"direction",mine?"out":"in"},
				{"text",str(row,"text")},{"sender",str(row,"sender")},{"status_label",status}};
			p.rows->addWidget(bubble(data,width,false,false,[](QString,QJsonObject){}));
		}
		p.rows->activate();
		QTimer::singleShot(0,this,[=,this] {
			if (plugin.app!=app || plugin.thread!=room) return;
			scroll->setValue(scroll->maximum()-(older?distance:0));
			markPluginRead();
		});
	});
}

void ChatWindow::State::markPluginRead() {
	auto &p=plugin;
	if (!online || !w->isActiveWindow() || !p.page->isVisible() || !p.findText->text().isEmpty()
			|| p.messages.isEmpty() || p.history->verticalScrollBar()->value()!=p.history->verticalScrollBar()->maximum()) return;
	for (const auto item : p.threads) {
		const auto row=item.toObject();
		if (str(row,"thread_id")!=p.thread || row["unread"].toInt()==0) continue;
		const auto req=host->send(u"plugin_read"_q,{{"app_id",p.app},{"thread_id",p.thread},
			{"seq",p.messages.last().toObject()["seq"]}});
		callbacks.insert(req,[this](bool ok,QJsonObject) {if (ok) refreshApps();});
		break;
	}
}

void ChatWindow::State::sendPluginReply() {
	auto &p=plugin;
	const auto key=draftName(p.app,p.thread);
	if (!online || !p.replyable || !p.send->isEnabled() || !p.page->isVisible() || !p.drafts.contains(key)) return;
	auto &draft=p.drafts[key];
	const auto text=draft.text.trimmed();
	if (text.isEmpty() || draft.sending) return;
	if (text.toUcs4().size()>3000) { notify(tr("Replies can contain up to 3,000 characters."));return; }
	if (draft.nonce.isEmpty()) draft.nonce=token().remove(u'-');
	draft.sending=true;
	p.edit->setReadOnly(true);
	p.send->setEnabled(false);
	const auto req=host->send(u"plugin_reply"_q,{{"app_id",p.app},{"thread_id",p.thread},
		{"event_id",p.target},{"text",text},{"client_token",draft.nonce}});
	callbacks.insert(req,[=,this](bool ok,QJsonObject) {
		auto &p=plugin;
		if (ok) p.drafts.remove(key);
		else {
			p.drafts[key].sending=false;
			notify(tr("Reply wasn’t queued. Check the latest message and try again."));
		}
		if (key==draftName(p.app,p.thread)) {
			if (ok) {
				const QSignalBlocker block(p.edit);
				p.edit->clear();
				p.findText->clear();
			}
			pluginHistory();
			p.edit->setFocus();
		}
		loadPluginThreads();
	});
}
