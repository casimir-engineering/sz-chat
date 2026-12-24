#include "ChatWindowState.h"
#include "ChatModels.h"

#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>

#include <QtCore/QJsonDocument>
#include <QtNetwork/QNetworkReply>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFormLayout>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QPlainTextEdit>
#include <QtWidgets/QScrollBar>

using namespace ChatUi;

namespace {
QJsonObject messageItem(const QString &role, const QString &content) {
	return {
		{ u"kind"_q, u"message"_q },
		{ u"direction"_q, role == u"user"_q ? u"out"_q : u"in"_q },
		{ u"text"_q, content },
	};
}

QString titleForChat(const QString &id, const QJsonObject &inbox, const QJsonObject &groups) {
	const auto group = id.startsWith(u"group:"_q);
	const auto raw = group ? id.mid(6) : id;
	const auto rows = group ? groups[u"groups"_q].toArray() : inbox[u"rows"_q].toArray();
	for (const auto &value : rows) {
		const auto row = value.toObject();
		if (str(row, group ? "group_id" : "conversation_id") == raw) return str(row, "title");
	}
	return QObject::tr("Unknown chat");
}

QString folderName(const QString &id, const QJsonObject &state) {
	for (const auto &value : state[u"folders"_q].toArray()) {
		const auto folder = value.toObject();
		if (str(folder, "id") == id) return str(folder, "name");
	}
	return QObject::tr("Folder");
}

QString reviewedAction(
		const QJsonObject &action,
		const QJsonObject &folderState,
		const QJsonObject &inbox,
		const QJsonObject &groups) {
	const auto label = str(action, "label");
	if (!label.isEmpty()) return label;
	const auto op = str(action, "op");
	const auto name = str(action, "name");
	const auto oldName = folderName(str(action, "folder_id"), folderState);
	QStringList chats;
	for (const auto &chat : action[u"chat_ids"_q].toArray()) chats.push_back(titleForChat(chat.toString(), inbox, groups));
	const auto selected = chats.isEmpty() ? QString() : QObject::tr(" · %1").arg(chats.join(u", "_q));
	if (op == u"create") return QObject::tr("Create folder “%1”%2").arg(name, selected);
	if (op == u"rename") return QObject::tr("Rename “%1” to “%2”").arg(oldName, name);
	if (op == u"delete") return QObject::tr("Delete folder “%1”").arg(oldName);
	if (op == u"move") return QObject::tr("Reorder folder");
	if (op == u"setting") return QObject::tr("Change %1").arg(str(action, "key"));
	if (op == u"set" || op == u"add" || op == u"remove") {
		return QObject::tr("%1 %2%3").arg(op == u"set" ? QObject::tr("Set")
			: op == u"add" ? QObject::tr("Add") : QObject::tr("Remove"), oldName, selected);
	}
	return QObject::tr("Update a chat folder");
}

void plain(QLabel *label) {
	label->setTextFormat(Qt::PlainText);
	label->setOpenExternalLinks(false);
}
}

void ChatWindow::State::buildAssistantPage() {
	assistantPage = panel();
	assistantPage->setObjectName(u"assistantPage"_q);
	pages->addWidget(assistantPage);
	const auto layout = new QVBoxLayout(assistantPage);
	layout->setContentsMargins(0, 0, 0, 0);
	layout->setSpacing(0);
	const auto header = panel(u"chatHeader"_q);
	const auto top = new QHBoxLayout(header);
	top->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	header->setFixedHeight(st::header);
	const auto back = iconButton(u"assistantBack"_q, tr("Back to chats"), u"back"_q);
	connect(back, &QPushButton::clicked, this, [this] {
		pages->setCurrentWidget(welcomePage);
		refreshList();
	});
	top->addWidget(back);

	assistantAgentChooser = new LongCombo();
	assistantAgentChooser->setObjectName(u"assistantAgentChooser"_q);
	assistantAgentChooser->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
	assistantAgentChooser->setMinimumContentsLength(10);
	assistantAgentChooser->setAccessibleName(tr("Assistant agent"));
	connect(assistantAgentChooser, &QComboBox::currentIndexChanged, this, [this](int index) {
		if (index < 0) return;
		const auto id = assistantAgentChooser->itemData(index).toString();
		if (assistantApplyPending) return;
		if (id == u"__new__"_q) {
			++assistantEpoch;
			if (assistantReply) assistantReply->abort();
			assistantAgentId.clear();
			assistantContextSummary->clear();
			assistantContextSummary->hide();
			assistantSend->setEnabled(true);
			assistantCancel->hide();
			assistantAgentVersion = 0;
			assistantAgentData = {};
			assistantModel = u"openai/gpt-4.1-mini"_q;
			assistantKey.clear();
			assistantHistory = {};
			assistantOnce = {};
			assistantHistoryOptIn = false;
			assistantTicket.clear();
			assistantWaitingReview = false;
			pendingAssistantActions = {};
			pendingAssistantControls = {};
			assistantComposer->clear();
			clear(assistantMessages);
			appendAssistantTurn(u"assistant"_q, tr("New assistant not saved yet. Set its name, model, and access."));
			assistantSettings();
		} else if (!id.isEmpty() && id != assistantAgentId) {
			selectAssistantAgent(id);
		}
	});
	assistantAgentChooser->setFrame(false);
	top->addWidget(assistantAgentChooser);
	top->addStretch();
	assistantButton->setCheckable(true);
	connect(pages, &QStackedWidget::currentChanged, this, [this] {
		assistantButton->setChecked(pages->currentWidget() == assistantPage);
	});
	const auto context = control(u"assistantContext"_q, tr("Share context"), [this] { assistantContext(); });
	top->addWidget(context);
	const auto settings = control(u"assistantSettings"_q, tr("Agent settings"), [this] { assistantSettings(); });
	top->addWidget(settings);
	layout->addWidget(header);
	assistantStatus = label({}, u"section"_q, true);
	assistantStatus->setObjectName(u"assistantStatus"_q);
	assistantStatus->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	assistantStatus->hide();
	const auto statusLine = new QHBoxLayout();
	statusLine->setContentsMargins(0, 0, st::gap, 0);
	statusLine->addWidget(assistantStatus, 1);
	assistantCancel = control(u"assistantCancelGeneration"_q, tr("Cancel"), [this] { cancelAssistantGeneration(); });
	assistantCancel->hide();
	statusLine->addWidget(assistantCancel);
	layout->addLayout(statusLine);
	assistantContextSummary = label(tr("No one-prompt chat access selected"), u"meta"_q, true);
	assistantContextSummary->setObjectName(u"assistantContextSummary"_q);
	assistantContextSummary->hide();
	layout->addWidget(assistantContextSummary);
	assistantHistoryView = scroll(u"assistantHistory"_q, &assistantMessages);
	assistantMessages->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	assistantMessages->setSpacing(st::unit);
	assistantMessages->setAlignment(Qt::AlignTop);
	layout->addWidget(assistantHistoryView, 1);
	const auto bar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(bar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	assistantComposer = new Composer();
	assistantComposer->setObjectName(u"assistantComposer"_q);
	assistantComposer->setAccessibleName(tr("Message the assistant"));
	assistantComposer->setPlaceholderText(tr("Ask the assistant"));
	assistantComposer->setMaximumHeight(st::composerHeight * 2);
	assistantComposer->submit = [this] { submitAssistantPrompt(); };
	inputs->addWidget(assistantComposer, 1);
	assistantSend = iconButton(u"assistantSend"_q, tr("Send to assistant"), u"send"_q);
	connect(assistantSend, &QPushButton::clicked, this, &State::submitAssistantPrompt);
	inputs->addWidget(assistantSend);
	layout->addWidget(bar);
	assistantNetwork = new QNetworkAccessManager(this);
	appendAssistantTurn(u"assistant"_q, tr("Choose a chat or folder to organize."));
}

void ChatWindow::State::assistant() {
	if (!online || !supportsFolders || (!currentCall.isEmpty() && !compact)) return;
	if (pages->currentWidget() != assistantPage) {
		closeConversation();
		pages->setCurrentWidget(assistantPage);
	}
	assistantButton->setChecked(true);
	assistantComposer->setFocus();
}

void ChatWindow::State::appendAssistantTurn(const QString &role, const QString &content) {
	if (content.isEmpty()) return;
	const auto width = std::clamp(assistantHistoryView->viewport()->width() * 3 / 4,
		st::sideMin, st::messageLimit);
	auto options = Bubble();
	options.limit = width;
	options.action = [=](QString command, QJsonObject) {
		if (command == u"copy") QApplication::clipboard()->setText(content);
	};
	const auto row = bubble(messageItem(role, content), options);
	row->setObjectName(role == u"user"_q ? u"assistantUserBubble"_q : u"assistantReplyBubble"_q);
	assistantMessages->addWidget(row);
	assistantMessages->activate();
	QTimer::singleShot(0, this, [this] {
		assistantHistoryView->verticalScrollBar()->setValue(assistantHistoryView->verticalScrollBar()->maximum());
	});
}

void ChatWindow::State::loadAssistantAgents(QString select) {
	if (!online || !supportsFolders) return;
	const auto request = host->send(u"assistant_agents"_q);
	callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
		if (!ok) return;
		assistantAgents = result[u"agents"_q].toArray();
		assistantAgentChooser->blockSignals(true);
		assistantAgentChooser->clear();
		for (const auto &value : assistantAgents) {
			const auto agent = value.toObject();
			assistantAgentChooser->addItem(str(agent, "name"), str(agent, "id"));
		}
		assistantAgentChooser->addItem(tr("New assistant…"), u"__new__"_q);
		assistantAgentChooser->blockSignals(false);
		if (!select.isEmpty()) {
			for (const auto &value : assistantAgents) {
				if (str(value.toObject(), "id") == select) {
					selectAssistantAgent(select);
					return;
				}
			}
		}
		if (assistantAgentId.isEmpty() && !assistantAgents.isEmpty()) {
			selectAssistantAgent(str(assistantAgents.first().toObject(), "id"));
		} else if (!assistantAgentId.isEmpty()) {
			selectAssistantAgent(assistantAgentId);
		}
	});
}

void ChatWindow::State::selectAssistantAgent(const QString &id) {
	if (assistantApplyPending) return;
	QJsonObject next;
	for (const auto &value : assistantAgents) {
		if (str(value.toObject(), "id") == id) { next = value.toObject(); break; }
	}
	if (next.isEmpty()) return;
	if (assistantAgentId != id || assistantAgentVersion != next[u"version"_q].toInt()) {
		++assistantEpoch;
		if (assistantReply) assistantReply->abort();
		assistantReply.clear();
		assistantKey.clear();
		assistantHistory = {};
		assistantOnce = {};
		assistantHistoryOptIn = false;
		assistantTicket.clear();
		assistantWaitingReview = false;
		assistantApplyPending = false;
		pendingAssistantActions = {};
		pendingAssistantControls = {};
		// With no agent selected, the text was kept from before a reconnect.
		if (!assistantAgentId.isEmpty()) assistantComposer->clear();
		assistantContextSummary->setText(tr("No one-prompt chat access selected"));
		assistantContextSummary->hide();
		assistantCancel->hide();
		assistantSend->setEnabled(true);
		if (assistantReviewCard) {
			assistantMessages->removeWidget(assistantReviewCard);
			assistantReviewCard->deleteLater();
			assistantReviewCard.clear();
		}
		clear(assistantMessages);
		appendAssistantTurn(u"assistant"_q, tr("%1 is ready. Choose what to share.").arg(str(next, "name")));
	}
	assistantAgentData = next;
	assistantAgentId = id;
	assistantAgentVersion = next[u"version"_q].toInt();
	assistantModel = str(next, "model");
	const auto index = assistantAgentChooser->findData(id);
	if (index >= 0) {
		assistantAgentChooser->blockSignals(true);
		assistantAgentChooser->setCurrentIndex(index);
		assistantAgentChooser->blockSignals(false);
	}
	const auto grant = obj(next, "grant");
	const auto any = flag(grant, "all") || !grant[u"chat_ids"_q].toArray().isEmpty()
		|| !grant[u"folder_ids"_q].toArray().isEmpty();
	assistantStatus->setText(any ? tr("Permanent context access is configured for this agent.")
		: tr("No permanent context access. Choose chats for one prompt or grant access in agent settings."));
	assistantStatus->show();
}

void ChatWindow::State::assistantSettings() {
	if (dialog || assistantApplyPending) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(assistantAgentId.isEmpty() ? tr("New assistant") : tr("Assistant access"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	const auto note = label(tr("Grant only the chats or folders this agent may use. The API key stays in memory for this app session."), u"meta"_q, true);
	plain(note);
	box->addWidget(note);
	const auto form = new QFormLayout();
	const auto agentName = str(assistantAgentData, "name");
	const auto name = new QLineEdit(agentName.isEmpty() ? tr("Assistant") : agentName);
	name->setObjectName(u"assistantAgentName"_q);
	name->setMaxLength(48);
	form->addRow(tr("Name"), name);
	const auto model = new QLineEdit(assistantModel);
	model->setObjectName(u"assistantModel"_q);
	model->setMaxLength(128);
	const auto models = new QHBoxLayout();
	models->setContentsMargins(0, 0, 0, 0);
	models->addWidget(model, 1);
	models->addWidget(control(u"chooseModel"_q, tr("Choose a model"), [=, this] {
		chooseModel(popup, model->text().trimmed(), [guard = QPointer<QLineEdit>(model)](QString id) {
			if (guard) guard->setText(id);
		});
	}));
	form->addRow(tr("Model"), models);
	const auto key = new QLineEdit();
	key->setObjectName(u"assistantKey"_q);
	key->setEchoMode(QLineEdit::Password);
	key->setPlaceholderText(assistantKey.isEmpty() ? tr("OpenRouter API key") : tr("Key saved in memory for this session"));
	key->setMaxLength(512);
	form->addRow(tr("API key for this session"), key);
	box->addLayout(form);
	const auto grant = obj(assistantAgentData, "grant");
	const auto all = new QCheckBox(tr("All eligible chats"));
	all->setObjectName(u"assistantGrantAll"_q);
	all->setChecked(flag(grant, "all"));
	box->addWidget(all);
	const auto titles = new QCheckBox(tr("Allow chat titles"));
	titles->setObjectName(u"assistantGrantTitles"_q);
	titles->setChecked(flag(grant, "titles"));
	box->addWidget(titles);
	const auto excerpts = new QCheckBox(tr("Allow latest message excerpts"));
	excerpts->setObjectName(u"assistantGrantExcerpts"_q);
	excerpts->setChecked(flag(grant, "excerpts"));
	box->addWidget(excerpts);
	const auto shareFolders = new QCheckBox(tr("Allow folder names and memberships"));
	shareFolders->setObjectName(u"assistantGrantFolders"_q);
	shareFolders->setChecked(flag(grant, "share_folders"));
	box->addWidget(shareFolders);
	const auto access = new QListWidget();
	access->setObjectName(u"assistantPermanentAccess"_q);
	access->setUniformItemSizes(true);
	auto selectedChats = QSet<QString>();
	for (const auto &value : grant[u"chat_ids"_q].toArray()) selectedChats.insert(value.toString());
	listCaption(access, tr("Chats"));
	const auto addChat = [&](QString id, QString display) {
		const auto item = new QListWidgetItem(display, access);
		item->setData(Qt::UserRole, id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(selectedChats.contains(id) ? Qt::Checked : Qt::Unchecked);
	};
	for (const auto &value : inbox[u"rows"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "conversation_id");
		if (!id.isEmpty() && id != u"you" && !carrier(id,false) && !flag(row, "blocked") && str(row, "request_direction").isEmpty()
			&& obj(row, "waiting").isEmpty()) addChat(id, str(row, "title"));
	}
	for (const auto &value : groupList[u"groups"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "group_id");
		if (!id.isEmpty() && str(row, "state") != u"invited" && str(row, "state") != u"declined")
			addChat(u"group:"_q + id, tr("Group · %1").arg(str(row, "title")));
	}
	auto selectedFolders = QSet<QString>();
	for (const auto &value : grant[u"folder_ids"_q].toArray()) selectedFolders.insert(value.toString());
	listCaption(access, tr("Folders"));
	for (const auto &value : folderState[u"folders"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "id");
		if (id.isEmpty()) continue;
		const auto item = new QListWidgetItem(tr("Folder · %1").arg(str(row, "name")), access);
		item->setData(Qt::UserRole, u"folder:"_q + id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(selectedFolders.contains(id) ? Qt::Checked : Qt::Unchecked);
	}
	box->addWidget(access, 1);
	ListSearch::above(access, box);
	connect(all, &QCheckBox::toggled, popup, [=](bool checked) {
		access->setEnabled(!checked);
		titles->setEnabled(true);
		excerpts->setEnabled(true);
		shareFolders->setEnabled(true);
	});
	const auto bottom = new QHBoxLayout();
	bottom->addWidget(control(u"assistantForgetKey"_q, tr("Forget key"), [=, this] {
		assistantKey.clear();
		++assistantEpoch;
		key->clear();
		key->setPlaceholderText(tr("OpenRouter API key"));
		if (!assistantSend->isEnabled()) cancelAssistantGeneration();
		assistantStatus->setText(tr("API key cleared."));
		assistantStatus->show();
	}));
	const auto remove = control(u"assistantDeleteAgent"_q, tr("Delete agent"), [=, this] {
		if (assistantAgentId.isEmpty() || !confirm(tr("Delete this assistant?"),
			tr("Its access grant and local agent profile will be removed."), tr("Delete assistant"))) return;
		popup->setEnabled(false);
		const QPointer<QDialog> guard(popup);
		const auto request = host->send(u"assistant_agent_delete"_q, {
			{u"agent_id"_q, assistantAgentId}, {u"agent_version"_q, assistantAgentVersion}
		});
		callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { guard->setEnabled(true); notify(tr("The agent changed. Refresh and try again.")); return; }
			++assistantEpoch;
			if (assistantReply) assistantReply->abort();
			assistantReply.clear();
			assistantKey.clear();
			assistantHistory = {};
			assistantOnce = {};
			assistantHistoryOptIn = false;
			assistantTicket.clear();
			assistantWaitingReview = false;
			pendingAssistantActions = {};
			pendingAssistantControls = {};
			clear(assistantMessages);
			assistantComposer->clear();
			assistantAgentId.clear();
			guard->accept();
			loadAssistantAgents();
		});
	});
	remove->setVisible(!assistantAgentId.isEmpty());
	bottom->addWidget(remove);
	bottom->addStretch();
	bottom->addWidget(control(u"assistantSettingsCancel"_q, tr("Cancel"), [popup] { popup->reject(); }));
	bottom->addWidget(control(u"assistantSettingsSave"_q, tr("Save agent"), [=, this] {
		const auto newName = name->text().trimmed();
		const auto candidate = model->text().trimmed();
		if (newName.isEmpty() || newName.toUcs4().size() > 48 || !modelName(candidate)) {
			notify(tr("Enter a name, and a model such as openai/gpt-4.1-mini."));
			return;
		}
		auto chats = QJsonArray();
		auto folders = QJsonArray();
		for (auto i = 0; i < access->count(); ++i) {
			const auto item = access->item(i);
			const auto id = item->data(Qt::UserRole).toString();
			if (id.isEmpty() || item->checkState() != Qt::Checked) continue;
			if (id.startsWith(u"folder:"_q)) folders.append(id.mid(7));
			else chats.append(id);
		}
		const auto grantValue = QJsonObject{
			{u"all"_q, all->isChecked()},
			{u"chat_ids"_q, all->isChecked() ? QJsonArray() : chats},
			{u"folder_ids"_q, all->isChecked() ? QJsonArray() : folders},
			{u"titles"_q, titles->isChecked()}, {u"excerpts"_q, excerpts->isChecked()},
			{u"share_folders"_q, shareFolders->isChecked()}
		};
		auto fields = QJsonObject{{u"name"_q, newName}, {u"model"_q, candidate}, {u"grant"_q, grantValue}};
		if (!assistantAgentId.isEmpty()) {
			fields.insert(u"agent_id"_q, assistantAgentId);
			fields.insert(u"agent_version"_q, assistantAgentVersion);
		}
		for (const auto c : key->text().trimmed()) {
			if (c.unicode() < 33 || c.unicode() > 126) {
				notify(tr("Check your OpenRouter key."));
				return;
			}
		}
		popup->setEnabled(false);
		const QPointer<QDialog> guard(popup);
		const auto request = host->send(u"assistant_agent_save"_q, fields);
		const auto enteredKey = key->text().trimmed();
		const auto existingId = assistantAgentId;
		const auto scopeChanged = !existingId.isEmpty()
			&& (obj(assistantAgentData, "grant") != grantValue || assistantModel != candidate);
		const auto previousKey = assistantKey;
		callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { guard->setEnabled(true); notify(tr("The agent changed. Refresh and try again.")); return; }
			const auto saved = obj(result, "agent");
			const auto savedId = str(saved, "id");
			if (savedId.isEmpty() || (!existingId.isEmpty() && existingId != savedId)) return;
			// Install the exact profile before assigning a credential. Never
			// leave a key queued for whichever agent happens to load next.
			const auto draft = assistantComposer->toPlainText();
			for (auto i = 0; i < assistantAgents.size(); ++i) {
				if (str(assistantAgents.at(i).toObject(), "id") == savedId) {
					assistantAgents.removeAt(i);
					break;
				}
			}
			assistantAgents.append(saved);
			selectAssistantAgent(savedId);
			if (assistantAgentId != savedId) return;
			assistantKey = !enteredKey.isEmpty() ? enteredKey : scopeChanged ? QString() : previousKey;
			if (!scopeChanged && !existingId.isEmpty()) assistantComposer->setPlainText(draft);
			guard->accept();
			loadAssistantAgents(str(saved, "id"));
		});
	}, true));
	box->addLayout(bottom);
	connect(popup, &QDialog::rejected, this, [this] {
		if (assistantAgentId.isEmpty() && online) loadAssistantAgents();
	});
	popup->show();
}

void ChatWindow::State::assistantContext() {
	if (dialog || assistantApplyPending) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("One-prompt access"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	const auto disclosure = label(tr("This grant lasts for the next prompt only. Permanent access is managed per agent. Nothing is shared unless you select it."), u"meta"_q, true);
	plain(disclosure);
	box->addWidget(disclosure);
	const auto all = new QCheckBox(tr("All eligible chats"));
	all->setObjectName(u"assistantOnceAll"_q);
	all->setChecked(flag(assistantOnce, "all"));
	box->addWidget(all);
	const auto titles = new QCheckBox(tr("Share titles"));
	titles->setObjectName(u"assistantOnceTitles"_q);
	titles->setChecked(flag(assistantOnce, "titles"));
	box->addWidget(titles);
	const auto excerpts = new QCheckBox(tr("Share latest excerpts"));
	excerpts->setObjectName(u"assistantOnceExcerpts"_q);
	excerpts->setChecked(flag(assistantOnce, "excerpts"));
	box->addWidget(excerpts);
	const auto shareFolders = new QCheckBox(tr("Share folder names and selected memberships"));
	shareFolders->setObjectName(u"assistantOnceFolders"_q);
	shareFolders->setChecked(flag(assistantOnce, "share_folders"));
	box->addWidget(shareFolders);
	const auto includeHistory = new QCheckBox(tr("Share this agent’s visible conversation history for this prompt"));
	includeHistory->setObjectName(u"assistantOnceHistory"_q);
	includeHistory->setChecked(assistantHistoryOptIn);
	box->addWidget(includeHistory);
	const auto list = new QListWidget();
	list->setObjectName(u"assistantOnceScopes"_q);
	list->setUniformItemSizes(false);
	auto chosenChats = QSet<QString>();
	for (const auto &value : assistantOnce[u"chat_ids"_q].toArray()) chosenChats.insert(value.toString());
	auto chosenFolders = QSet<QString>();
	for (const auto &value : assistantOnce[u"folder_ids"_q].toArray()) chosenFolders.insert(value.toString());
	listCaption(list, tr("Chats"));
	const auto addChat = [&](QString id, QString title) {
		const auto item = new QListWidgetItem(title, list);
		item->setData(Qt::UserRole, id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(chosenChats.contains(id) ? Qt::Checked : Qt::Unchecked);
	};
	for (const auto &value : inbox[u"rows"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "conversation_id");
		if (!id.isEmpty() && id != u"you" && !carrier(id,false) && !flag(row, "blocked") && str(row, "request_direction").isEmpty()
			&& obj(row, "waiting").isEmpty()) addChat(id, str(row, "title"));
	}
	for (const auto &value : groupList[u"groups"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "group_id");
		if (!id.isEmpty() && str(row, "state") != u"invited" && str(row, "state") != u"declined")
			addChat(u"group:"_q + id, tr("Group · %1").arg(str(row, "title")));
	}
	listCaption(list, tr("Folders"));
	for (const auto &value : folderState[u"folders"_q].toArray()) {
		const auto row = value.toObject();
		const auto id = str(row, "id");
		if (id.isEmpty()) continue;
		const auto item = new QListWidgetItem(tr("Folder · %1").arg(str(row, "name")), list);
		item->setData(Qt::UserRole, u"folder:"_q + id);
		item->setFlags(item->flags() | Qt::ItemIsUserCheckable);
		item->setCheckState(chosenFolders.contains(id) ? Qt::Checked : Qt::Unchecked);
	}
	box->addWidget(list, 1);
	ListSearch::above(list, box);
	connect(all, &QCheckBox::toggled, popup, [list](bool checked) { list->setEnabled(!checked); });
	const auto bottom = new QHBoxLayout();
	bottom->addStretch();
	bottom->addWidget(control(u"assistantContextCancel"_q, tr("Cancel"), [popup] { popup->reject(); }));
	bottom->addWidget(control(u"assistantContextSave"_q, tr("Save selection"), [=, this] {
		auto chats = QJsonArray();
		auto folders = QJsonArray();
		QStringList summary;
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			const auto id = item->data(Qt::UserRole).toString();
			if (id.isEmpty() || item->checkState() != Qt::Checked) continue;
			if (id.startsWith(u"folder:"_q)) {
				folders.append(id.mid(7));
				summary.push_back(item->text());
			} else {
				chats.append(id);
				summary.push_back(item->text());
			}
		}
		assistantOnce = QJsonObject{{u"all"_q, all->isChecked()},
			{u"chat_ids"_q, all->isChecked() ? QJsonArray() : chats},
			{u"folder_ids"_q, all->isChecked() ? QJsonArray() : folders},
			{u"titles"_q, titles->isChecked()}, {u"excerpts"_q, excerpts->isChecked()},
			{u"share_folders"_q, shareFolders->isChecked()}};
		assistantHistoryOptIn = includeHistory->isChecked();
		assistantContextSummary->setText(summary.isEmpty() && !all->isChecked()
			? tr("No one-prompt chat access selected")
			: all->isChecked() ? tr("One prompt: all eligible chats")
			: tr("One prompt: %1").arg(summary.join(u", "_q)));
		if (shareFolders->isChecked()) assistantContextSummary->setText(assistantContextSummary->text() + tr(" · folder names"));
		assistantContextSummary->show();
		popup->accept();
	}));
	box->addLayout(bottom);
	popup->show();
}

void ChatWindow::State::submitAssistantPrompt() {
	if (!online || !assistantSend->isEnabled() || assistantApplyPending || assistantWaitingReview || assistantAgentId.isEmpty()) return;
	const auto prompt = assistantComposer->toPlainText().trimmed();
	if (prompt.isEmpty() || prompt.toUcs4().size() > 8000) return;
	if (assistantKey.isEmpty()) {
		assistantStatus->setText(tr("Add your OpenRouter key in Agent settings."));
		assistantStatus->show();
		assistantSettings();
		return;
	}
	if (prompt.contains(assistantKey) || assistantModel.contains(assistantKey)) {
		assistantStatus->setText(tr("Remove the API key from your message or model name."));
		return;
	}
	assistantComposer->clear();
	appendAssistantTurn(u"user"_q, prompt);
	const auto epoch = assistantEpoch;
	const auto keySnapshot = assistantKey;
	assistantStatus->setText(tr("Thinking…"));
	assistantStatus->show();
	assistantCancel->show();
	assistantSend->setEnabled(false);
	auto controls = QJsonArray();
	const auto registerControl = [&](QString id, QString description) {
		controls.append(QJsonObject{{u"id"_q, id}, {u"description"_q, description}});
	};
	registerControl(u"settings"_q, tr("Open the local profile and settings screen. Does not change a setting."));
	registerControl(u"chats"_q, tr("Show the main chat list. Chats in a folder show in their folder."));
	registerControl(u"add_friends"_q, tr("Open the local Add friends screen. Does not send a request."));
	registerControl(u"calls"_q, tr("Request a voice call to one selected direct chat. The app asks for confirmation before dialing."));
	registerControl(u"search"_q, tr("Fill the local chat search field with your search terms; does not submit the search."));
	registerControl(u"drafts"_q, tr("Open one selected chat to review its local draft. Does not send the draft."));
	registerControl(u"theme"_q, tr("Open the local appearance menu; you choose the theme."));
	registerControl(u"notifications"_q, tr("Open local notification settings; you choose any changes."));
	registerControl(u"profile"_q, tr("Open the local profile screen."));
	registerControl(u"relay"_q, tr("Open local relay settings; you choose any changes."));
	registerControl(u"updates"_q, tr("Open the local profile where update checking is available."));
	// Archive and pin actions are not available in this desktop client yet.
	const auto permanent = obj(assistantAgentData, "grant");
	const auto once = assistantOnce;
	QHash<QString, QPair<QString, QString>> chatInfo;
	QStringList eligible;
	const auto addEligible = [&](QString id, QString title, QString excerpt) {
		if (id.isEmpty() || id == u"you" || carrier(id,false) || chatInfo.contains(id)) return;
		chatInfo.insert(id, {title.left(256), excerpt.left(2000)});
		eligible.push_back(id);
	};
	for (const auto &value : inbox[u"rows"_q].toArray()) {
		const auto row = value.toObject();
		if (!flag(row, "blocked") && str(row, "request_direction").isEmpty() && obj(row, "waiting").isEmpty())
			addEligible(str(row, "conversation_id"), str(row, "title"), str(row, "subtitle"));
	}
	for (const auto &value : groupList[u"groups"_q].toArray()) {
		const auto row = value.toObject();
		if (str(row, "state") != u"invited" && str(row, "state") != u"declined")
			addEligible(u"group:"_q + str(row, "group_id"), str(row, "title"), str(row, "preview"));
	}
	QHash<QString, QPair<bool, bool>> permissions;
	QStringList order;
	const auto allow = [&](const QString &id, bool title, bool excerpt) {
		if (!chatInfo.contains(id)) return;
		if (!permissions.contains(id)) order.push_back(id);
		auto current = permissions.value(id, {false, false});
		current.first |= title;
		current.second |= excerpt;
		permissions.insert(id, current);
	};
	const auto addGrant = [&](const QJsonObject &grant) {
		QStringList ids;
		if (flag(grant, "all")) ids.append(eligible);
		for (const auto &value : grant[u"chat_ids"_q].toArray()) ids.push_back(value.toString());
		for (const auto &folderId : grant[u"folder_ids"_q].toArray()) {
			for (const auto &folderValue : folderState[u"folders"_q].toArray()) {
				const auto folder = folderValue.toObject();
				if (str(folder, "id") != folderId.toString()) continue;
				for (const auto &member : folder[u"chat_ids"_q].toArray()) ids.push_back(member.toString());
				break;
			}
		}
		for (const auto &id : ids) allow(id, flag(grant, "titles"), flag(grant, "excerpts"));
	};
	addGrant(permanent);
	addGrant(once);
	if (order.size() > 2000) {
		assistantOnce = {};
		assistantHistoryOptIn = false;
		assistantContextSummary->hide();
		assistantComposer->setPlainText(prompt);
		assistantSend->setEnabled(true);
		assistantCancel->hide();
		assistantStatus->setText(tr("This scope includes more than 2,000 chats. Choose fewer chats or folders."));
		return;
	}
	auto chats = QJsonArray();
	for (const auto &id : order) {
		const auto info = chatInfo.value(id);
		const auto permission = permissions.value(id);
		auto item = QJsonObject{{u"id"_q, id}, {u"title"_q, permission.first ? info.first : QString()}};
		if (permission.second && !info.second.isEmpty()) item.insert(u"excerpt"_q, info.second);
		chats.append(item);
	}
	const auto shareFolders = flag(permanent, "share_folders") || flag(once, "share_folders");
	const auto historyForRequest = assistantHistoryOptIn ? assistantHistory : QJsonArray();
	const auto request = QJsonObject{
		{u"revision"_q, folderRevision}, {u"agent_id"_q, assistantAgentId},
		{u"agent_version"_q, assistantAgentVersion}, {u"once"_q, once},
		{u"prompt"_q, prompt}, {u"model"_q, assistantModel},
		{u"history"_q, historyForRequest}, {u"chats"_q, chats},
		{u"share_folders"_q, shareFolders}, {u"controls"_q, controls}
	};
	assistantOnce = {};
	assistantHistoryOptIn = false;
	assistantContextSummary->setText(tr("No one-prompt chat access selected"));
	assistantContextSummary->hide();
	const auto requestId = host->send(u"assistant_prepare"_q, request);
	callbacks.insert(requestId, [=, this](bool ok, QJsonObject result) mutable {
		if (!online || epoch != assistantEpoch || keySnapshot != assistantKey) return;
		if (!ok) { assistantSend->setEnabled(true); assistantCancel->hide(); assistantStatus->setText(tr("Couldn’t prepare the assistant request.")); return; }
		const auto body = obj(result, "body");
		if (body.isEmpty() || QJsonDocument(body).toJson(QJsonDocument::Compact).contains(keySnapshot.toUtf8())) { assistantSend->setEnabled(true); assistantCancel->hide(); assistantStatus->setText(tr("Assistant request was rejected.")); return; }
		assistantTicket = str(result, "ticket");
		if (assistantTicket.isEmpty()) {
			assistantSend->setEnabled(true);
			assistantCancel->hide();
			assistantStatus->setText(tr("Assistant request was rejected."));
			return;
		}
		const auto ticket = assistantTicket;
		const auto handleResponse = [=, this](QByteArray bytes) {
			if (epoch != assistantEpoch || keySnapshot != assistantKey) return;
			assistantSend->setEnabled(true);
			assistantCancel->hide();
			assistantReply.clear();
			QJsonParseError parse;
			const auto response = QJsonDocument::fromJson(bytes, &parse).object();
			const auto choices = response[u"choices"_q].toArray();
			if (parse.error != QJsonParseError::NoError || choices.isEmpty()) {
				assistantStatus->setText(tr("OpenRouter returned an unreadable response."));
				return;
			}
			const auto choice = choices.first().toObject();
			const auto content = str(obj(choice, "message"), "content");
			if (str(choice, "finish_reason") != u"stop" || content.isEmpty()) {
				assistantStatus->setText(tr("Assistant response was incomplete."));
				return;
			}
			assistantSend->setEnabled(false);
			auto planRequest = request;
			planRequest.insert(u"ticket"_q, ticket);
			planRequest.insert(u"content"_q, content);
			const auto planId = host->send(u"assistant_plan"_q, planRequest);
			callbacks.insert(planId, [=, this](bool ok, QJsonObject plan) {
				if (epoch != assistantEpoch || keySnapshot != assistantKey) return;
				assistantCancel->hide();
				assistantSend->setEnabled(true);
				if (!ok || str(plan, "ticket") != ticket) {
					assistantStatus->setText(tr("Couldn’t validate the assistant response."));
					return;
				}
				assistantHistory.append(QJsonObject{{u"role"_q, u"user"_q}, {u"content"_q, prompt}});
				assistantHistory.append(QJsonObject{{u"role"_q, u"assistant"_q}, {u"content"_q, str(plan, "reply")} });
				while (assistantHistory.size() > 12) assistantHistory.removeFirst();
				appendAssistantTurn(u"assistant"_q, str(plan, "reply"));
				applyAssistantPlan(plan);
			});
		};
#ifdef SZCHAT_LOCAL_ONLY
		w->setProperty("assistantTestBody", QJsonDocument(body).toJson(QJsonDocument::Compact));
		const auto testResponse = w->property("assistantTestResponse").toByteArray();
		if (testResponse.isEmpty()) {
			assistantSend->setEnabled(true);
			assistantCancel->hide();
			assistantStatus->setText(tr("No test assistant response is configured."));
			return;
		}
		QTimer::singleShot(0, this, [handleResponse, testResponse] { handleResponse(testResponse); });
#else
		auto http = QNetworkRequest(QUrl(u"https://openrouter.ai/api/v1/chat/completions"_q));
		http.setTransferTimeout(90000);
		http.setAttribute(QNetworkRequest::CookieLoadControlAttribute, QNetworkRequest::Manual);
		http.setAttribute(QNetworkRequest::CookieSaveControlAttribute, QNetworkRequest::Manual);
		http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
		http.setRawHeader("Authorization", QByteArray("Bearer ") + keySnapshot.toUtf8());
		http.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::ManualRedirectPolicy);
		http.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
		http.setAttribute(QNetworkRequest::CacheSaveControlAttribute, QNetworkRequest::Manual);
		const auto reply = assistantNetwork->post(http, QJsonDocument(body).toJson(QJsonDocument::Compact));
		assistantReply = reply;
		connect(reply, &QNetworkReply::readyRead, this, [reply] {
			if (reply->bytesAvailable() > 1024 * 1024) reply->abort();
		});
		connect(reply, &QNetworkReply::finished, this, [=, this]() mutable {
			if (epoch != assistantEpoch || keySnapshot != assistantKey) {
				reply->abort();
				reply->deleteLater();
				return;
			}
			assistantSend->setEnabled(true);
			assistantCancel->hide();
			assistantReply.clear();
			if (reply->error() != QNetworkReply::NoError
				|| reply->bytesAvailable() > 1024 * 1024
				|| reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() != 200) {
				assistantStatus->setText(tr("OpenRouter request failed. Check the connection and model."));
				reply->deleteLater();
				return;
			}
			const auto bytes = reply->readAll();
			reply->deleteLater();
			handleResponse(bytes);
		});
#endif
	});
}

void ChatWindow::State::cancelAssistantGeneration() {
	++assistantEpoch;
	if (assistantReply) assistantReply->abort();
	assistantReply.clear();
	assistantOnce = {};
	assistantHistoryOptIn = false;
	assistantTicket.clear();
	assistantSend->setEnabled(true);
	assistantCancel->hide();
	assistantStatus->setText(tr("Request cancelled. One-prompt access was cleared."));
	assistantStatus->show();
}

void ChatWindow::State::applyAssistantPlan(const QJsonObject &plan) {
	pendingAssistantActions = plan[u"actions"_q].toArray();
	pendingAssistantControls = plan[u"controls"_q].toArray();
	if (pendingAssistantActions.isEmpty() && pendingAssistantControls.isEmpty()) {
		assistantTicket.clear();
		assistantStatus->setText(tr("Ready when you are."));
		assistantStatus->show();
		return;
	}
	assistantWaitingReview = true;
	assistantStatus->setText(tr("Needs your input · Review changes"));
	assistantStatus->show();
	const auto card = panel(u"assistantReviewCard"_q);
	assistantReviewCard = card;
	card->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Maximum);
	const auto box = new QVBoxLayout(card);
	box->setContentsMargins(st::margin, st::gap, st::margin, st::gap);
	const auto list = new QListWidget();
	list->setObjectName(u"assistantPlanReview"_q);
	for (const auto &value : pendingAssistantActions) {
		const auto action = value.toObject();
		const auto item = new QListWidgetItem(reviewedAction(action, folderState, inbox, groupList), list);
		item->setTextAlignment(Qt::AlignLeft | Qt::AlignVCenter);
	}
	for (const auto &entry : pendingAssistantControls) {
		const auto action = entry.toObject();
		auto text = tr("Open %1").arg(str(action, "id").replace(u'_', u' '));
		const auto value = str(action, "value");
		if (!value.isEmpty()) text += tr(" · “%1”").arg(value);
		QStringList targets;
		for (const auto &chat : action[u"chat_ids"_q].toArray()) targets.push_back(titleForChat(chat.toString(), inbox, groupList));
		if (!targets.isEmpty()) text += tr(" · %1").arg(targets.join(u", "_q));
		list->addItem(text);
	}
	list->setWordWrap(true);
	list->setTextElideMode(Qt::ElideNone);
	list->setFixedHeight(std::clamp(list->count() * (list->fontMetrics().height() + st::unit), 48, 210));
	box->addWidget(list);
	const auto controls = new QHBoxLayout();
	const auto cancel = control(u"assistantPlanCancel"_q, tr("Discard"), [this, card] {
		assistantMessages->removeWidget(card);
		card->deleteLater();
		assistantWaitingReview = false;
		pendingAssistantActions = {};
		pendingAssistantControls = {};
		assistantTicket.clear();
		assistantStatus->setText(tr("Ready when you are."));
	});
	controls->addStretch();
	controls->addWidget(cancel);
	const auto apply = control(u"assistantPlanApply"_q, tr("Apply"), [=, this] {
		if (!online || assistantApplyPending || card->property("applying").toBool()) return;
		const auto controlsToRun = pendingAssistantControls;
		const auto actionsToApply = pendingAssistantActions;
		const auto agentId = assistantAgentId;
		const auto agentVersion = assistantAgentVersion;
		const auto ticket = assistantTicket;
		const QPointer<QWidget> cardGuard(card);
		card->setProperty("applying", true);
		assistantApplyPending = true;
		assistantAgentChooser->setEnabled(false);
		for (const auto button : card->findChildren<QPushButton*>()) button->setEnabled(false);
		const auto runControls = [this, controlsToRun] {
			for (const auto &value : controlsToRun) runAssistantControl(value.toObject());
		};
		const auto request = host->send(u"chat_folders_apply"_q, {
			{u"revision"_q, folderRevision}, {u"agent"_q, true},
			{u"agent_id"_q, agentId}, {u"agent_version"_q, agentVersion},
			{u"ticket"_q, ticket}, {u"actions"_q, actionsToApply}
		});
		callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
			assistantApplyPending = false;
			assistantAgentChooser->setEnabled(true);
			if (!online || assistantAgentId != agentId || assistantAgentVersion != agentVersion
				|| assistantTicket != ticket || !cardGuard) return;
			if (!ok) {
				cardGuard->setProperty("applying", false);
				for (const auto button : cardGuard->findChildren<QPushButton*>()) button->setEnabled(true);
				assistantStatus->setText(tr("State changed while you reviewed. Refresh the plan and review again."));
				return;
			}
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			assistantTicket.clear();
			assistantMessages->removeWidget(cardGuard);
			cardGuard->deleteLater();
			assistantWaitingReview = false;
			pendingAssistantActions = {};
			pendingAssistantControls = {};
			assistantStatus->setText(actionsToApply.isEmpty() ? tr("Ready") : tr("Changes applied. Undo in Folders."));
			loadFolders();
			runControls();
		});
	}, true);
	controls->addWidget(apply);
	box->addLayout(controls);
	assistantMessages->addWidget(card);
	assistantMessages->activate();
	assistantHistoryView->verticalScrollBar()->setValue(assistantHistoryView->verticalScrollBar()->maximum());
}

void ChatWindow::State::runAssistantControl(const QJsonObject &action) {
	const auto id = str(action, "id");
	const auto value = str(action, "value").left(4000);
	const auto chats = action[u"chat_ids"_q].toArray();
	const auto target = chats.isEmpty() ? QString() : chats.first().toString();
	if (id == u"chats" || id == u"groups") {
		search->clear();
		chooseFolder();
		pages->setCurrentWidget(welcomePage);
	} else if (id == u"add_friends") {
		addFriends();
	} else if (id == u"profile" || id == u"settings" || id == u"updates") {
		profile();
	} else if (id == u"relay") {
		profile();
		meshSettings();
	} else if (id == u"notifications") {
		profile();
		notificationSettings();
	} else if (id == u"theme") {
		chooseTheme();
	} else if (id == u"search") {
		pages->setCurrentWidget(welcomePage);
		search->setText(value);
		search->setFocus();
		search->selectAll();
	} else if (id == u"drafts") {
		if (target.startsWith(u"group:"_q)) open(target.mid(6), true, group(target.mid(6)));
		else if (!target.isEmpty() && !target.startsWith(u"app:"_q)) open(target, false, contact(target));
	} else if (id == u"calls") {
		if (target.startsWith(u"group:"_q) || target.isEmpty()) {
			notify(tr("Choose a direct chat before starting a call."));
			return;
		}
		const auto person = contact(target);
		if (person.isEmpty() || !confirm(tr("Start a voice call?"),
			tr("Call %1 now? This will notify the other person.").arg(str(person, "title")), tr("Call"))) return;
		open(target, false, person);
		beginCall();
	}
}
