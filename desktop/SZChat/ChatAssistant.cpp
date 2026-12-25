#include "ChatWindowState.h"
#include "ChatModels.h"
#include "ChatSecret.h"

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
			leaveTalk();
			assistantAgentId.clear();
			assistantAgentVersion = 0;
			assistantAgentData = {};
			assistantModel = u"openai/gpt-4.1-mini"_q;
			showTalk();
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
	talk.fixButton = control(u"assistantFix"_q, {}, [this] {
		const auto fix = talk.fix;
		if (fix) fix();
	});
	talk.fixButton->hide();
	statusLine->addWidget(talk.fixButton);
	assistantCancel = control(u"assistantCancelGeneration"_q, tr("Stop"), [this] { stopAsking({}); });
	assistantCancel->hide();
	statusLine->addWidget(assistantCancel);
	layout->addLayout(statusLine);
	assistantHistoryView = scroll(u"assistantHistory"_q, &assistantMessages);
	assistantMessages->setContentsMargins(st::margin, st::inset, st::margin, st::inset);
	assistantMessages->setSpacing(st::unit);
	assistantMessages->setAlignment(Qt::AlignTop);
	layout->addWidget(assistantHistoryView, 1);
	const auto above = [=](QWidget *&line, QLabel *&words, const QString &name) {
		line = panel(u"assistantLine"_q);
		const auto across = new QHBoxLayout(line);
		across->setContentsMargins(st::inset, st::unit, st::inset, st::unit);
		words = label({}, u"meta"_q, true);
		words->setObjectName(name);
		plain(words);
		across->addWidget(words, 1);
		layout->addWidget(line);
		return across;
	};
	above(talk.readsLine, talk.reads, u"assistantReads"_q)
		->addWidget(control(u"assistantChangeAccess"_q, tr("Change…"), [this] { assistantSettings(); }));
	const auto drop = iconButton(u"assistantDropContext"_q, tr("Leave these chats out"), u"close"_q);
	above(talk.onceLine, assistantContextSummary, u"assistantContextSummary"_q)->addWidget(drop);
	connect(drop, &QPushButton::clicked, this, [this] {
		assistantOnce = {};
		showAccess();
	});
	const auto bar = panel(u"composerBar"_q);
	const auto inputs = new QHBoxLayout(bar);
	inputs->setContentsMargins(st::inset, st::gap, st::inset, st::gap);
	const auto attach = iconButton(u"assistantContext"_q, tr("Attach chats to your next message"), u"attach"_q);
	connect(attach, &QPushButton::clicked, this, &State::assistantContext);
	inputs->addWidget(attach);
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
	talk.timer.setSingleShot(true);
	talk.timer.setInterval(500);
	connect(&talk.timer, &QTimer::timeout, this, &State::keepTalk);
	connect(assistantComposer, &QPlainTextEdit::textChanged, this, [this] { talk.timer.start(); });
	connect(QCoreApplication::instance(), &QCoreApplication::aboutToQuit, this, [this] {
		keepTalk();
		// The store may be open by now.
		if (translation.passing && !translation.key.isEmpty()) (void)ChatSecret::write(translation.owner, translation.key);
	});
	showTalk();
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
	const auto other = assistantAgentId != id;
	if (other && !assistantAgentId.isEmpty()) leaveTalk();
	// A plan was made with the access of that moment.
	else if (assistantAgentVersion != next[u"version"_q].toInt()) {
		if (assistantWaitingReview) dropPlan();
		stopAsking({});
	}
	assistantAgentData = next;
	assistantAgentId = id;
	assistantAgentVersion = next[u"version"_q].toInt();
	assistantModel = str(next, "model");
	if (other) openTalk();
	if (other) assistantProblem(talk.ready ? QString() : tr("Your earlier conversation can’t be opened right now. What you write now isn’t saved."));
	if (!assistantWaitingReview) showTalk();
	const auto index = assistantAgentChooser->findData(id);
	if (index >= 0) {
		assistantAgentChooser->blockSignals(true);
		assistantAgentChooser->setCurrentIndex(index);
		assistantAgentChooser->blockSignals(false);
	}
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
	const auto note = label(tr("What you allow here goes along with every message to this agent, until you change it."), u"meta"_q, true);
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
	const auto keys = new QHBoxLayout();
	keys->setContentsMargins(0, 0, 0, 0);
	const auto key = label({});
	key->setObjectName(u"assistantKeyState"_q);
	keys->addWidget(key, 1);
	const auto enter = button({}, u"assistantEnterKey"_q);
	keys->addWidget(enter);
	const auto forget = button(tr("Forget key"), u"assistantForgetKey"_q);
	keys->addWidget(forget);
	form->addRow(tr("OpenRouter key"), keys);
	const auto showKey = [=, this] {
		const auto there = !translationKey().isEmpty();
		key->setText(there ? translation.passing ? tr("Set until you quit SZ Chat") : tr("Saved")
			: translation.passing && ChatSecret::kept() ? tr("Can’t be opened right now") : tr("None yet"));
		enter->setText(there ? tr("Change…") : tr("Enter a key…"));
		forget->setVisible(there);
	};
	showKey();
	connect(enter, &QPushButton::clicked, popup, [=, this] {
		askKey(popup, [=, guard = QPointer<QDialog>(popup)](QString) { if (guard) showKey(); });
	});
	connect(forget, &QPushButton::clicked, popup, [=, this] {
		if (!confirm(tr("Forget your OpenRouter key?"), tr("The assistant, translations with OpenRouter and pictures you generate stop working until you enter a key again."), tr("Forget key"))) return;
		forgetTranslationKey(account);
		if (talk.asking) stopAsking({});
		if (!translationKey().isEmpty()) notify(tr("Couldn’t delete your key. Try again."));
		showKey();
		if (!assistantWaitingReview) showTalk();
	});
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
	const auto empty = control(u"assistantClearTalk"_q, tr("Clear assistant chat"), [=, this] {
		if (!confirm(tr("Clear this conversation?"), tr("%1 won’t remember it.").arg(str(assistantAgentData, "name")), tr("Clear"))) return;
		stopAsking({});
		dropPlan();
		talk.turns.clear();
		talk.ready = true;
		assistantComposer->clear();
		keepTalk();
		showTalk();
		popup->accept();
	});
	empty->setVisible(!assistantAgentId.isEmpty() && !talk.turns.isEmpty());
	bottom->addWidget(empty);
	const auto remove = control(u"assistantDeleteAgent"_q, tr("Delete agent"), [=, this] {
		if (assistantAgentId.isEmpty() || !confirm(tr("Delete this assistant?"),
			tr("Your conversation with it is deleted too."), tr("Delete assistant"))) return;
		popup->setEnabled(false);
		const QPointer<QDialog> guard(popup);
		const auto request = host->send(u"assistant_agent_delete"_q, {
			{u"agent_id"_q, assistantAgentId}, {u"agent_version"_q, assistantAgentVersion}
		});
		callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { guard->setEnabled(true); notify(tr("The agent changed. Refresh and try again.")); return; }
			stopAsking({});
			talk.turns.clear();
			talk.ready = true;
			assistantComposer->clear();
			keepTalk();
			leaveTalk();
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
		popup->setEnabled(false);
		const QPointer<QDialog> guard(popup);
		const auto request = host->send(u"assistant_agent_save"_q, fields);
		const auto existingId = assistantAgentId;
		callbacks.insert(request, [=, this](bool ok, QJsonObject result) {
			if (!guard) return;
			if (!ok) { guard->setEnabled(true); notify(tr("The agent changed. Refresh and try again.")); return; }
			const auto saved = obj(result, "agent");
			const auto savedId = str(saved, "id");
			if (savedId.isEmpty() || (!existingId.isEmpty() && existingId != savedId)) return;
			for (auto i = 0; i < assistantAgents.size(); ++i) {
				if (str(assistantAgents.at(i).toObject(), "id") == savedId) {
					assistantAgents.removeAt(i);
					break;
				}
			}
			assistantAgents.append(saved);
			selectAssistantAgent(savedId);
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
	popup->setWindowTitle(tr("Attach chats"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::sideMin, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	const auto disclosure = label(tr("These go along with your next message only."), u"meta"_q, true);
	plain(disclosure);
	box->addWidget(disclosure);
	const auto all = new QCheckBox(tr("All eligible chats"));
	all->setObjectName(u"assistantOnceAll"_q);
	const auto fresh = assistantOnce.isEmpty();
	all->setChecked(flag(assistantOnce, "all"));
	box->addWidget(all);
	const auto titles = new QCheckBox(tr("Names of the chats"));
	titles->setObjectName(u"assistantOnceTitles"_q);
	titles->setChecked(fresh || flag(assistantOnce, "titles"));
	box->addWidget(titles);
	const auto excerpts = new QCheckBox(tr("The latest message of each chat"));
	excerpts->setObjectName(u"assistantOnceExcerpts"_q);
	excerpts->setChecked(fresh || flag(assistantOnce, "excerpts"));
	box->addWidget(excerpts);
	const auto shareFolders = new QCheckBox(tr("Names of your folders, and which of these chats are in them"));
	shareFolders->setObjectName(u"assistantOnceFolders"_q);
	shareFolders->setChecked(flag(assistantOnce, "share_folders"));
	box->addWidget(shareFolders);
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
	bottom->addWidget(control(u"assistantContextSave"_q, tr("Attach"), [=, this] {
		auto chats = QJsonArray();
		auto folders = QJsonArray();
		for (auto i = 0; i < list->count(); ++i) {
			const auto item = list->item(i);
			const auto id = item->data(Qt::UserRole).toString();
			if (id.isEmpty() || item->checkState() != Qt::Checked) continue;
			if (id.startsWith(u"folder:"_q)) {
				folders.append(id.mid(7));
			} else {
				chats.append(id);
			}
		}
		assistantOnce = QJsonObject{{u"all"_q, all->isChecked()},
			{u"chat_ids"_q, all->isChecked() ? QJsonArray() : chats},
			{u"folder_ids"_q, all->isChecked() ? QJsonArray() : folders},
			{u"titles"_q, titles->isChecked()}, {u"excerpts"_q, excerpts->isChecked()},
			{u"share_folders"_q, shareFolders->isChecked()}};
		// Boxes alone open nothing.
		if (accessSummary(assistantOnce).isEmpty()) assistantOnce = {};
		showAccess();
		popup->accept();
	}));
	box->addLayout(bottom);
	popup->show();
}

// What the library makes the request from. `told` gets what was attached to the prompt, for the questions that follow.
QJsonObject ChatWindow::State::assistantRequest(const QString &prompt, QString *told) {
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
	// The assistant can’t archive or pin on a computer yet.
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
	addGrant(once);
	const auto attached = QSet<QString>(order.cbegin(), order.cend());
	addGrant(permanent);
	if (order.size() > 2000) return {};
	auto chats = QJsonArray(), shown = QJsonArray();
	for (const auto &id : order) {
		const auto info = chatInfo.value(id);
		const auto permission = permissions.value(id);
		auto item = QJsonObject{{u"id"_q, id}, {u"title"_q, permission.first ? info.first : QString()}};
		if (permission.second && !info.second.isEmpty()) item.insert(u"excerpt"_q, info.second);
		chats.append(item);
		if (!attached.contains(id) || (!permission.first && !item.contains(u"excerpt"_q))) continue;
		item.remove(u"id"_q);
		shown.append(item);
	}
	if (!shown.isEmpty()) {
		*told += u"\n\nChats attached to this message:\n"_q
			+ QString::fromUtf8(QJsonDocument(shown).toJson(QJsonDocument::Compact));
	}
	const auto shareFolders = flag(permanent, "share_folders") || flag(once, "share_folders");
	return {
		{u"revision"_q, folderRevision}, {u"agent_id"_q, assistantAgentId},
		{u"agent_version"_q, assistantAgentVersion}, {u"once"_q, once},
		{u"prompt"_q, prompt}, {u"model"_q, assistantModel},
		{u"history"_q, QJsonArray()}, {u"chats"_q, chats},
		{u"share_folders"_q, shareFolders}, {u"controls"_q, controls}
	};
}

void ChatWindow::State::applyAssistantPlan(const QJsonObject &plan) {
	pendingAssistantActions = plan[u"actions"_q].toArray();
	pendingAssistantControls = plan[u"controls"_q].toArray();
	if (pendingAssistantActions.isEmpty() && pendingAssistantControls.isEmpty()) {
		assistantTicket.clear();
		assistantProblem({});
		return;
	}
	assistantWaitingReview = true;
	assistantProblem(tr("Look through the changes below, then apply or discard them."));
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
	const auto cancel = control(u"assistantPlanCancel"_q, tr("Discard"), [this] {
		dropPlan();
		assistantProblem(tr("Nothing was changed."));
		tellAssistant(u"(The person declined these changes.)"_q);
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
				assistantProblem(tr("Your chats or folders changed meanwhile. Discard this and ask again."));
				return;
			}
			folderState = result;
			folderRevision = result[u"revision"_q].toInt();
			dropPlan();
			assistantProblem(actionsToApply.isEmpty() ? QString() : tr("Done. You can undo this in Folders."));
			tellAssistant(u"(The person applied these changes.)"_q);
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
		else if (!target.isEmpty() && !linkedRef(target)) open(target, false, contact(target));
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
