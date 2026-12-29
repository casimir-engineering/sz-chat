#include "ChatAgent.h"
#include "ChatModels.h"
#include "ChatRows.h"
#include "ChatSecret.h"

#include <QtWidgets/QCheckBox>
#include <QtWidgets/QFormLayout>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QScrollBar>

#include <algorithm>

// The windows of the Assistant: its name, model and key, and what it can read.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kLinkedRow = Qt::UserRole + 1;
constexpr auto kMostChats = 2000;
constexpr auto kMostFolders = 512;

}

bool ChatWindow::State::Agent::asksLess() const {
	const auto free = rights().allowed();
	return std::any_of(free.begin(), free.end(), [](const QString &tool) {
		const auto known = ToolBox::get().named(tool);
		return known && !known->always.isEmpty();
	});
}

void ChatWindow::State::Agent::settings() {
	if (s->dialog || run) return;
	const auto fresh = s->assistantAgentId.isEmpty();
	const auto popup = new QDialog(s->w);
	s->dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"assistantDialog"_q);
	popup->setWindowTitle(fresh ? tr("New assistant") : tr("Agent settings"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setMinimumWidth(st::columnWidth + st::sideMin);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto form = new QFormLayout();
	const auto agentName = str(s->assistantAgentData, "name");
	const auto name = new QLineEdit(agentName.isEmpty() ? tr("Assistant") : agentName);
	name->setObjectName(u"assistantAgentName"_q);
	name->setMaxLength(48);
	form->addRow(tr("Name"), name);
	const auto model = new QLineEdit(s->assistantModel);
	model->setObjectName(u"assistantModel"_q);
	model->setMaxLength(128);
	const auto models = new QHBoxLayout();
	models->setContentsMargins(0, 0, 0, 0);
	models->addWidget(model, 1);
	models->addWidget(s->control(u"chooseModel"_q, tr("Choose a model"), [=, this] {
		s->chooseModel(popup, model->text().trimmed(), [guard = QPointer<QLineEdit>(model)](QString id) {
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
		const auto there = !s->translationKey().isEmpty();
		const auto passing = s->translation.passing;
		key->setText(there ? passing ? tr("Set until you quit SZ Chat") : tr("Saved")
			: passing && ChatSecret::kept() ? tr("Can’t be opened right now") : tr("None yet"));
		enter->setText(there ? tr("Change…") : tr("Enter a key…"));
		forget->setVisible(there);
	};
	showKey();
	connect(enter, &QPushButton::clicked, popup, [=, this] {
		s->askKey(popup, [=, guard = QPointer<QDialog>(popup)](QString) { if (guard) showKey(); });
	});
	connect(forget, &QPushButton::clicked, popup, [=, this] {
		if (!s->confirm(tr("Forget your OpenRouter key?"), tr("The assistant, translations with OpenRouter and pictures you generate stop working until you enter a key again."), tr("Forget key"))) return;
		s->forgetTranslationKey(s->account);
		if (!s->translationKey().isEmpty()) s->notify(tr("Couldn’t delete your key. Try again."));
		showKey();
		s->showTalk();
	});
	box->addLayout(form);
	box->addWidget(label(tr("What it can do"), u"section"_q));
	const auto switches = std::make_shared<QList<QPair<QString, QCheckBox*>>>();
	const auto noted = [box](QWidget *note) {
		const auto line = new QHBoxLayout();
		line->setContentsMargins(st::radius + st::gap, 0, 0, 0);
		line->addWidget(note);
		box->addLayout(line);
	};
	for (const auto &one : abilities()) {
		const auto check = settingCheck(box, u"assistantCan-"_q + one.key, one.title, rights().can(one.key));
		switches->append({ one.key, check });
		// A new one has to be there before it can be allowed any chats.
		if (one.key != u"read" || fresh) {
			if (!one.note.isEmpty()) noted(label(one.note, u"meta"_q, true));
			continue;
		}
		const auto line = panel();
		const auto reads = new QHBoxLayout(line);
		reads->setContentsMargins(0, 0, 0, 0);
		const auto what = label({}, {}, true);
		what->setObjectName(u"assistantSettingsReads"_q);
		const auto show = [=, this] {
			const auto can = reading();
			what->setText(can.isEmpty() ? tr("Can’t read your chats") : can);
		};
		show();
		reads->addWidget(what, 1);
		reads->addWidget(s->control(u"assistantSettingsAccess"_q, tr("Change…"), [=, this] { access(true, popup, show); }), 0, Qt::AlignTop);
		noted(line);
		line->setVisible(check->isChecked());
		connect(check, &QCheckBox::toggled, line, &QWidget::setVisible);
	}
	const auto turnedOff = [switches] {
		auto result = QStringList();
		for (const auto &[key, check] : *switches) if (!check->isChecked()) result.append(key);
		return result;
	};
	auto free = QStringList();
	for (const auto &tool : rights().allowed()) {
		const auto known = ToolBox::get().named(tool);
		if (known && !known->always.isEmpty()) free.append(known->always);
	}
	if (!free.isEmpty()) {
		const auto view = panel();
		const auto across = new QHBoxLayout(view);
		across->setContentsMargins(0, 0, 0, 0);
		across->addWidget(label(tr("Allowed without asking you: %1").arg(free.join(u", "_q)), {}, true), 1);
		across->addWidget(s->control(u"assistantAskAgain"_q, tr("Ask me again"), [=, this] {
			rights().askAgain();
			view->hide();
		}));
		box->addWidget(view);
	}
	box->addStretch(1);
	box->addSpacing(st::gap);
	const auto bottom = new QHBoxLayout();
	const auto empty = s->control(u"assistantClearTalk"_q, tr("Clear assistant chat"), [=, this] {
		if (!s->confirm(tr("Clear this conversation?"), tr("%1 won’t remember it.").arg(str(s->assistantAgentData, "name")), tr("Clear"))) return;
		s->talk.turns.clear();
		s->talk.ready = true;
		s->talk.pending.remove(s->talkFile());
		s->assistantComposer->clear();
		leave();
		refs = {};
		s->keepTalk();
		s->showTalk();
		popup->accept();
	});
	empty->setVisible(!fresh && !s->talk.turns.isEmpty());
	bottom->addWidget(empty);
	const auto remove = s->control(u"assistantDeleteAgent"_q, tr("Delete agent"), [=, this] {
		if (fresh || !s->confirm(tr("Delete this assistant?"), tr("Your conversation with it is deleted too."), tr("Delete assistant"))) return;
		popup->setEnabled(false);
		const auto id = s->assistantAgentId, owner = s->account;
		const auto guard = QPointer<QDialog>(popup);
		s->askQuietly(u"assistant_agent_delete"_q, { { u"agent_id"_q, id }, { u"agent_version"_q, s->assistantAgentVersion } }, [=, this](bool ok, QJsonObject) {
			if (!ok) {
				if (guard) guard->setEnabled(true);
				return s->notify(tr("Couldn’t delete it. Try again."));
			}
			Rights::forget(owner, id);
			s->talk.turns.clear();
			s->talk.ready = true;
			s->talk.pending.remove(s->talkFile());
			s->assistantComposer->clear();
			s->keepTalk();
			s->leaveTalk();
			s->assistantAgentId.clear();
			if (guard) guard->accept();
			s->loadAssistantAgents();
		});
	});
	remove->setVisible(!fresh);
	bottom->addWidget(remove);
	bottom->addStretch();
	bottom->addWidget(s->control(u"assistantSettingsCancel"_q, tr("Cancel"), [popup] { popup->reject(); }));
	bottom->addWidget(s->control(u"assistantSettingsSave"_q, tr("Save"), [=, this] {
		const auto newName = name->text().trimmed();
		const auto candidate = model->text().trimmed();
		if (newName.isEmpty() || newName.toUcs4().size() > 48 || !modelName(candidate)) {
			return s->notify(tr("Enter a name, and a model such as openai/gpt-4.1-mini."));
		}
		popup->setEnabled(false);
		const auto guard = QPointer<QDialog>(popup);
		const auto done = [=, this, off = turnedOff(), owner = s->account, id = s->assistantAgentId](bool ok) {
			if (ok) {
				// A new one is chosen as soon as it is there.
				if (fresh && owner == s->account) s->rememberAgent();
				Rights(owner, fresh ? s->assistantAgentId : id).setOff(off);
				if (off.contains(u"read"_q)) once = {};
			}
			if (!guard) return;
			guard->setEnabled(true);
			if (!ok) return s->notify(tr("Couldn’t save this. Try again."));
			guard->accept();
			s->loadAssistantAgents(s->assistantAgentId);
			s->showTalk();
		};
		if (fresh) return save(newName, candidate, {}, false, done);
		// A new name or model is no new access.
		s->askQuietly(u"assistant_agent_save"_q, {
			{ u"agent_id"_q, s->assistantAgentId }, { u"agent_version"_q, s->assistantAgentVersion },
			{ u"name"_q, newName }, { u"model"_q, candidate }, { u"grant"_q, grant().encode() },
		}, [=](bool ok, QJsonObject) { done(ok); });
	}, true));
	box->addLayout(bottom);
	connect(popup, &QDialog::rejected, s, [state = s] {
		if (state->assistantAgentId.isEmpty() && state->online) state->loadAssistantAgents();
	});
	popup->show();
}

void ChatWindow::State::Agent::access(bool lasting, QWidget *over, std::function<void()> done) {
	if ((s->dialog && !over) || run || s->assistantAgentId.isEmpty()) return;
	// The switch for it is there.
	if (!over && !rights().can(u"read"_q)) return settings();
	refresh();
	const auto held = rights();
	const auto old = whole();
	struct Choice {
		bool lasting = false;
		bool all = false;
		QSet<QString> chats, folders;
		bool joined = false; // What counts for the other length was shown as well.
		bool chose = false; // The person clicked “All chats” here, on or off,
		bool wider = false; // and it was on, with the linked apps.
	};
	const auto choice = std::make_shared<Choice>();
	const auto had = held.reads() ? old : Access(); // Names only, from before, doesn’t turn into more by itself.
	const auto next = once;
	choice->lasting = lasting;
	const auto &begin = lasting ? had : next;
	choice->all = begin.all;
	choice->chats = begin.chats;
	choice->folders = begin.folders;
	// All chats, but not those of linked apps: the person said so, or wasn’t asked yet.
	const auto partly = had.all && hasLinked() && held.linked() != Linked::Yes;
	const auto less = !held.reads() ? reading() : QString();

	const auto popup = new QDialog(over ? over : s->w);
	if (!over) s->dialog = popup;
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setObjectName(u"assistantAccess"_q);
	popup->setWindowTitle(tr("What it can read"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + 2 * st::margin, st::dialogHeight + st::header);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	box->addWidget(label(tr("How long"), u"section"_q));
	const auto length = std::make_shared<std::function<void(bool)>>();
	box->addWidget(howLong(tr("Next message only"), lasting, [length](bool until) { if (*length) (*length)(until); }));
	const auto full = label(tr("It can already read all your chats. To change that, choose “Until I turn it off”."), {}, true);
	full->setObjectName(u"assistantAlreadyAll"_q);
	box->addWidget(full);
	const auto before = label(less.isEmpty() ? QString() : tr("%1. Save replaces that with what you choose here.").arg(less), {}, true);
	before->setObjectName(u"assistantBefore"_q);
	box->addWidget(before);
	const auto all = new QCheckBox();
	all->setObjectName(u"assistantGrantAll"_q);
	box->addWidget(all);
	const auto part = panel();
	const auto across = new QHBoxLayout(part);
	across->setContentsMargins(0, 0, 0, 0);
	const auto partText = label({}, {}, true);
	partText->setObjectName(u"assistantPart"_q);
	across->addWidget(partText, 1);
	const auto include = button({}, u"assistantIncludeLinked"_q);
	across->addWidget(include);
	box->addWidget(part);
	const auto list = new QListWidget();
	list->setObjectName(u"assistantScopes"_q);
	list->setUniformItemSizes(true);
	box->addWidget(list, 1);
	const auto search = ListSearch::above(list, box);
	const auto includes = label({}, u"meta"_q, true);
	includes->setObjectName(u"assistantFoldersNote"_q);
	box->addWidget(includes);
	const auto rest = panel(); // Keeps the buttons at the bottom without the list.
	rest->setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Expanding);
	box->addWidget(rest);
	box->addWidget(label(tr("Names and messages it reads go to OpenRouter and the company that runs the model."), u"meta"_q, true));

	// For the next message only, what it can read anyway is shown as such and stays as it is.
	const auto already = [=] { return choice->lasting ? Access() : had; };
	const auto open = [=, this] {
		auto result = scope(already());
		result.removeIf([this](const QString &ref) { return !always(ref); });
		return result;
	};
	const auto newFolders = [=] { return choice->folders - had.folders; };
	const auto show = [=, this] {
		const auto whole = !choice->lasting && had.all && !partly;
		full->setVisible(whole);
		before->setVisible(choice->lasting && !less.isEmpty());
		all->setVisible(!whole);
		all->setChecked(choice->all);
		// It says what it gives, unless a part of that is left out as before.
		const auto left = choice->lasting && partly && choice->all && !choice->wider;
		all->setText(list->property("linked").toBool() && !left ? tr("All chats, also those of your linked apps") : tr("All chats"));
		// The same for folders with such chats in them.
		const auto inFolders = choice->lasting && !choice->all && !choice->wider && !wouldInclude() && linkedIn(choice->folders);
		const auto some = left ? singles().size() : 0;
		partText->setText(inFolders ? tr("Without the chats of your linked apps in these folders.")
			: some ? tr("Only %1 from your linked apps now.").arg(some) : tr("Without your linked apps now."));
		include->setText(some ? tr("Include them all") : tr("Include them"));
		part->setVisible(left || inFolders);
		const auto withLinked = !inFolders && linkedIn(choice->folders);
		includes->setText(!choice->lasting ? tr("Also the chats of your linked apps in these folders.")
			: withLinked ? tr("It can then also read chats that you add to the folder later, and those of linked apps in it.")
			: tr("It can then also read chats that you add to the folder later."));
		// Empty boxes beside “All chats” would say that it can’t read those.
		const auto listed = !whole && !choice->all;
		list->setVisible(listed);
		if (!listed) search->hide();
		else search->refresh();
		includes->setVisible(listed && (choice->lasting ? !newFolders().isEmpty() : withLinked));
		rest->setVisible(!listed);
	};
	const auto fill = [=, this] {
		const auto quiet = QSignalBlocker(list);
		const auto down = list->verticalScrollBar()->value();
		list->clear();
		list->setProperty("linked", hasLinked());
		const auto known = open();
		const auto given = already().folders;
		const auto add = [&](const QString &ref, const QString &text, bool on, bool fixed) {
			const auto item = new QListWidgetItem(fixed ? tr("%1 · Already allowed").arg(text) : text);
			item->setData(Qt::UserRole, ref);
			item->setFlags(fixed ? Qt::NoItemFlags : Qt::ItemIsEnabled | Qt::ItemIsUserCheckable);
			item->setCheckState(on || fixed ? Qt::Checked : Qt::Unchecked);
			list->addItem(item);
			return item;
		};
		const auto named = [&](const Chat &chat) { return chat.together ? tr("Group · %1").arg(chat.title) : chat.title; };
		// The person’s own chats, then their folders. Linked apps come below, each with its own caption.
		listCaption(list, tr("Chats"));
		auto tabs = QStringList();
		for (const auto &ref : order) {
			const auto chat = chats.value(ref);
			if (linkedRef(ref)) {
				if (!tabs.contains(chat.tab)) tabs.append(chat.tab);
			} else if (!chat.blocked && !chat.invited) {
				add(ref, named(chat), choice->chats.contains(ref), known.contains(ref));
			}
		}
		const auto items = folders().items;
		if (!items.isEmpty()) listCaption(list, tr("Folders"));
		for (const auto &folder : items) add(u"folder:"_q + folder.id, folder.name, choice->folders.contains(folder.id), given.contains(folder.id));
		for (const auto &tab : tabs) {
			listCaption(list, tab)->setData(kLinkedRow, true);
			for (const auto &ref : order) {
				const auto chat = chats.value(ref);
				if (!linkedRef(ref) || chat.tab != tab) continue;
				add(ref, named(chat), choice->chats.contains(ref), known.contains(ref))->setIcon(appIcon(chat.source, chat.tab));
			}
		}
		list->verticalScrollBar()->setValue(down);
		show();
	};
	fill();
	loadList(beside, [=, guard = QPointer<QDialog>(popup)] { if (guard) fill(); });
	connect(list, &QListWidget::itemChanged, popup, [=](QListWidgetItem *item) {
		const auto ref = item->data(Qt::UserRole).toString();
		const auto on = item->checkState() == Qt::Checked;
		auto &where = ref.startsWith(u"folder:"_q) ? choice->folders : choice->chats;
		const auto id = ref.startsWith(u"folder:"_q) ? ref.mid(7) : ref;
		if (on) where.insert(id);
		else where.remove(id);
		show();
	});
	connect(all, &QCheckBox::clicked, popup, [=](bool on) {
		choice->all = choice->wider = on; // Off again, the folders below are as before.
		choice->chose = true;
		show();
	});
	connect(include, &QPushButton::clicked, popup, [=] {
		choice->wider = true;
		show();
	});
	*length = [=](bool until) {
		if (until == choice->lasting) return;
		choice->lasting = until;
		// The first time, what already counts for the other length comes along.
		if (!std::exchange(choice->joined, true)) {
			const auto &other = until ? had : next;
			choice->chats += other.chats;
			choice->folders += other.folders;
		}
		// All chats until it is turned off doesn’t become all chats for the next message: that would open more than was chosen.
		if (!choice->chose) choice->all = next.all || (until && had.all);
		fill();
	};

	const auto bottom = new QHBoxLayout();
	bottom->addStretch();
	bottom->addWidget(s->control(u"assistantAccessCancel"_q, tr("Cancel"), [popup] { popup->reject(); }));
	bottom->addWidget(s->control(u"assistantAccessSave"_q, tr("Save"), [=, this] {
		if (!choice->lasting && had.all && !partly) return popup->accept();
		auto given = Access{ .all = choice->all };
		if (!given.all) {
			given.chats = choice->chats - open();
			given.folders = choice->folders - already().folders;
			if (given.chats.size() > kMostChats || given.folders.size() > kMostFolders) {
				return s->notify(tr("Choose up to 2,000 chats and 512 folders."));
			}
		} else if (choice->lasting && !choice->wider) {
			// Chats of linked apps that were chosen one by one stay, as long as all chats doesn’t mean those.
			given.chats = held.linkedChats();
		}
		given.titles = given.excerpts = given.some();
		if (!choice->lasting) {
			once = given;
			s->showAccess();
			return popup->accept();
		}
		given.shares = old.shares;
		const auto wider = given.all ? choice->wider || !had.all : !given.folders.isEmpty() && (choice->wider || wouldInclude());
		const auto finish = [=, this] {
			// What was shown here together with the rest is replaced by this choice.
			if (choice->joined) once = {};
			else if (!(given.all && rights().linked() != Linked::Yes)) once = once.beyond(given);
			s->showTalk();
			popup->accept();
			if (done) done();
		};
		const auto same = given.all == had.all && given.folders == (had.all ? QSet<QString>() : had.folders)
			&& (given.all ? !wider : given.chats == had.chats && !choice->wider);
		if (same && less.isEmpty()) return finish();
		popup->setEnabled(false);
		save(str(s->assistantAgentData, "name"), s->assistantModel, given, wider, [=, this, guard = QPointer<QDialog>(popup)](bool ok) {
			if (!guard) return;
			guard->setEnabled(true);
			if (!ok) return s->notify(tr("Couldn’t save this. Try again."));
			finish();
		});
	}, true));
	box->addLayout(bottom);
	popup->show();
}
