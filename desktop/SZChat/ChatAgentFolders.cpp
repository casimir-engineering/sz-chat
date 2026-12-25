#include "ChatAgentFolders.h"

#include "DesktopPch.h"

#include <algorithm>
#include <numeric>

namespace ChatAgent {
namespace {

QString key(const QString &name) {
	return name.trimmed().toLower();
}

QString letters(const QString &text) {
	auto result = QString();
	for (const auto letter : plain(text)) if (letter.isLetterOrNumber()) result.append(letter);
	return result;
}

// One letter in five may be wrong, missing or too many.
bool nearly(const QString &a, const QString &b) {
	const auto most = std::min(a.size(), b.size()) / 5;
	if (!most || std::abs(a.size() - b.size()) > most) return false;
	auto row = QList<qsizetype>(b.size() + 1);
	std::iota(row.begin(), row.end(), 0);
	for (auto i = qsizetype(); i < a.size(); ++i) {
		auto next = QList<qsizetype>(b.size() + 1);
		next[0] = i + 1;
		for (auto k = qsizetype(); k < b.size(); ++k) {
			next[k + 1] = std::min({ next[k] + 1, row[k + 1] + 1, row[k] + (a[i] == b[k] ? 0 : 1) });
		}
		row = next;
	}
	return row.last() <= most;
}

}

Folders Folders::read(const QJsonObject &state) {
	auto result = Folders();
	result.revision = state[u"revision"].toInt();
	for (const auto value : state[u"folders"].toArray()) {
		auto one = Folder{ value[u"id"].toString(), value[u"name"].toString(), value[u"parent_id"].toString(), {}, value[u"tab"].toString() };
		for (const auto chat : value[u"chat_ids"].toArray()) one.chats.append(chat.toString());
		result.items.append(one);
	}
	return result;
}

const Folder *Folders::with(const QString &id) const {
	for (const auto &one : items) if (!id.isEmpty() && one.id == id) return &one;
	return nullptr;
}

const Folder *Folders::called(const QString &name) const {
	for (const auto &one : items) if (key(one.name) == key(name)) return &one;
	return nullptr;
}

QString Folders::linked(const QString &tab) const {
	return tabs.contains(tab) ? tab : QString();
}

QStringList Folders::inside(const QString &parent) const {
	auto result = QStringList();
	for (const auto &one : items) if (one.parent == parent) result.append(one.id);
	return result;
}

bool Folders::within(QString folder, const QString &outer) const {
	for (auto left = items.size(); left >= 0; --left) {
		if (folder == outer) return true;
		const auto one = with(folder);
		if (!one) return false;
		folder = one->parent;
	}
	return false;
}

QJsonObject folderChats(QStringView op, const QString &folder, const QStringList &chats) {
	return { { u"op"_q, op.toString() }, { u"folder_id"_q, folder }, { u"chat_ids"_q, QJsonArray::fromStringList(chats) } };
}

QJsonObject placeFolder(const QString &folder, const QString &parent, int place, const QString &tab) {
	auto result = QJsonObject{ { u"op"_q, u"place"_q }, { u"folder_id"_q, folder } };
	if (!parent.isEmpty()) result.insert(u"parent_id"_q, parent);
	else if (!tab.isEmpty()) result.insert(u"tab"_q, tab);
	if (place >= 0) result.insert(u"index"_q, place);
	return result;
}

Folder folderFor(const Folders &all, const QString &name) {
	auto wanted = plain(name).trimmed();
	for (const auto quote : { u'“', u'”', u'"' }) wanted.remove(quote);
	if (wanted.startsWith(u"the ")) wanted.remove(0, 4);
	if (wanted.endsWith(u" folder")) wanted.chop(7);
	wanted = wanted.trimmed();
	const auto core = letters(wanted);
	const auto with = [&](auto fits) {
		auto result = QList<Folder>();
		for (const auto &one : all.items) if (fits(one)) result.append(one);
		return result;
	};
	auto hits = with([&](const Folder &one) { return one.name == name; });
	if (hits.isEmpty()) hits = with([&](const Folder &one) { return !core.isEmpty() && letters(one.name) == core; });
	if (hits.isEmpty()) hits = with([&](const Folder &one) { return !wanted.isEmpty() && found(wanted, one.name); });
	if (hits.isEmpty()) hits = with([&](const Folder &one) { return letters(one.name).size() > 2 && core.contains(letters(one.name)); });
	if (hits.isEmpty()) hits = with([&](const Folder &one) { return nearly(letters(one.name), core); });
	if (hits.size() == 1) return hits.first();
	const auto names = [](const QList<Folder> &list) {
		auto result = QStringList();
		for (const auto &one : list) result.append(one.name);
		return result.join(u", "_q);
	};
	throw Refusal{ hits.size() > 1
		? u"Several folders fit: %1. Ask the person which one they mean, unless their words say it."_q.arg(names(hits))
		: all.items.isEmpty() ? u"There are no folders yet. folder_create makes one."_q
		: u"There is no folder %1. There are: %2. If one of them is clearly meant, use it, else ask the person."_q.arg(name, names(all.items)) };
}

FolderPlan::FolderPlan(Folders base, const QList<PlannedFolder> &given, bool take)
: _base(std::move(base)) {
	if (given.isEmpty() || given.size() > 200) throw Refusal{ u"Give 1 to 200 folders."_q };
	auto planned = QHash<QString, QString>();
	for (const auto &one : given) {
		if (one.name.isEmpty() || one.name.toUcs4().size() > 80) throw Refusal{ u"A name has 1 to 80 letters: "_q + one.name };
		if (planned.contains(key(one.name))) {
			throw Refusal{ u"The folder %1 is in the plan twice. Every name can be there only once, also in different folders. "
				"Choose names such as “%1 (%2)”."_q.arg(one.name, one.parent.isEmpty() ? u"other"_q : one.parent) };
		}
		planned.insert(key(one.name), one.name);
	}
	auto parents = QHash<QString, QString>();
	for (const auto &one : given) {
		if (one.parent.isEmpty()) continue;
		if (!_base.nested) throw Refusal{ u"Folders can’t be inside folders here yet. Give a plan without in."_q };
		const auto there = _base.called(one.parent);
		parents.insert(key(one.name), planned.contains(key(one.parent)) ? planned.value(key(one.parent))
			: there ? there->name : folderFor(_base, one.parent).name);
	}
	// The one above, by the plan or as it is now.
	const auto above = [&](const QString &name) {
		const auto wanted = parents.value(key(name));
		if (!wanted.isEmpty()) return wanted;
		const auto there = _base.called(name);
		const auto parent = there ? _base.with(there->parent) : nullptr;
		return parent ? parent->name : QString();
	};
	auto depths = QHash<QString, int>();
	auto stays = QHash<QString, QStringList>(); // Chat to the folders of the plan it is in.
	for (const auto &one : given) {
		auto depth = 0;
		for (auto at = above(one.name); !at.isEmpty(); at = above(at)) {
			if (++depth > 100) throw Refusal{ u"The folder %1 would be inside itself."_q.arg(one.name) };
		}
		const auto old = _base.called(one.name);
		auto step = Step{ old ? old->name : one.name, old ? old->id : QString(), parents.value(key(one.name)), false, {} };
		const auto outer = old ? _base.with(old->parent) : nullptr;
		step.moves = old && !step.parent.isEmpty() && (!outer || key(outer->name) != key(step.parent));
		for (const auto &chat : one.chats) {
			stays[chat].append(key(one.name));
			if (!step.add.contains(chat) && !(old && old->chats.contains(chat))) step.add.append(chat);
		}
		depths.insert(key(step.name), depth);
		_steps.append(step);
	}
	std::ranges::stable_sort(_steps, {}, [&](const Step &step) { return depths.value(key(step.name)); });
	if (!take) return;
	for (const auto &folder : _base.items) {
		for (const auto &chat : folder.chats) {
			if (stays.contains(chat) && !stays.value(chat).contains(key(folder.name))) _leaving[folder.id].append(chat);
		}
	}
}

int FolderPlan::made() const {
	return int(std::ranges::count_if(_steps, [](const Step &step) { return step.folder.isEmpty(); }));
}

QStringList FolderPlan::chats() const {
	auto result = QStringList();
	for (const auto &step : _steps) result += step.add;
	result.removeDuplicates();
	return result;
}

bool FolderPlan::empty() const {
	return _leaving.isEmpty() && std::ranges::none_of(_steps, [](const Step &step) {
		return step.folder.isEmpty() || step.moves || !step.add.isEmpty();
	});
}

QList<PlanRow> FolderPlan::rows() const {
	const auto step = [this](const QString &name) -> const Step* {
		for (const auto &one : _steps) if (key(one.name) == key(name)) return &one;
		return nullptr;
	};
	auto names = QStringList();
	auto parents = QHash<QString, QString>();
	// Folders that only hold others of the plan are there too.
	const std::function<void(QString)> show = [&](QString name) {
		if (parents.contains(key(name))) return;
		const auto planned = step(name);
		auto parent = planned ? planned->parent : QString();
		if (parent.isEmpty()) {
			const auto there = _base.called(name);
			const auto outer = there ? _base.with(there->parent) : nullptr;
			if (outer) parent = outer->name;
		}
		if (!parent.isEmpty()) show(parent);
		names.append(name);
		parents.insert(key(name), key(parent));
	};
	for (const auto &one : _steps) show(one.name);
	auto result = QList<PlanRow>();
	const std::function<void(QString, int)> under = [&](QString parent, int depth) {
		for (const auto &name : names) {
			if (parents.value(key(name)) != parent) continue;
			const auto planned = step(name);
			result.append({ depth, name, planned && planned->folder.isEmpty(), planned ? planned->add : QStringList() });
			under(key(name), depth + 1);
		}
	};
	under({}, 0);
	return result;
}

Task<> FolderPlan::run(ApplyFolders apply) {
	auto now = _base;
	const auto id = [&](const QString &name) {
		const auto made = _created.value(key(name));
		if (!made.isEmpty()) return made;
		const auto there = now.called(name);
		if (!there) throw Refusal{ u"The folder %1 isn’t there any more."_q.arg(name) };
		return there->id;
	};
	// A folder gets its ID when it is made, so those inside it come after it.
	auto left = QList<Step>();
	for (const auto &step : _steps) if (step.folder.isEmpty()) left.append(step);
	while (!left.isEmpty()) {
		auto waiting = QSet<QString>();
		for (const auto &step : left) waiting.insert(key(step.name));
		auto ready = QList<Step>(), later = QList<Step>();
		for (const auto &step : left) (step.parent.isEmpty() || !waiting.contains(key(step.parent)) ? ready : later).append(step);
		if (ready.isEmpty()) throw Refusal{ u"These folders would be inside each other."_q };
		auto actions = QJsonArray();
		for (const auto &step : ready) {
			auto action = QJsonObject{ { u"op"_q, u"create"_q }, { u"name"_q, step.name }, { u"chat_ids"_q, QJsonArray::fromStringList(step.add) } };
			if (!step.parent.isEmpty()) action.insert(u"parent_id"_q, id(step.parent));
			actions.append(action);
		}
		const auto before = now;
		now = co_await apply([actions](const Folders &) { return actions; });
		for (const auto &step : ready) {
			const auto made = now.called(step.name);
			if (made && !before.with(made->id)) _created.insert(key(step.name), made->id);
		}
		left = later;
	}
	auto rest = QJsonArray();
	for (const auto &step : _steps) {
		if (step.folder.isEmpty()) continue;
		if (step.moves) rest.append(placeFolder(step.folder, id(step.parent)));
		if (!step.add.isEmpty()) rest.append(folderChats(u"add", step.folder, step.add));
	}
	for (auto i = _leaving.cbegin(); i != _leaving.cend(); ++i) rest.append(folderChats(u"remove", i.key(), i.value()));
	while (!rest.isEmpty()) {
		auto part = QJsonArray();
		while (!rest.isEmpty() && part.size() < 500) part.append(rest.takeAt(0));
		now = co_await apply([part](const Folders &) { return part; });
	}
}

QJsonArray FolderPlan::back(const Folders &now, const std::function<bool(const QString&)> &there) const {
	auto result = QJsonArray();
	// One whose making wasn’t confirmed is known by its name.
	const auto made = [&](const Step &step) {
		const auto known = _created.value(key(step.name));
		if (!known.isEmpty()) return known;
		const auto live = now.called(step.name);
		return live && !_base.with(live->id) ? live->id : QString();
	};
	const auto among = [](const QStringList &some, const QStringList &all, bool in) {
		auto chats = QStringList();
		for (const auto &chat : some) if (all.contains(chat) == in) chats.append(chat);
		return chats;
	};
	auto ours = QSet<QString>(), moved = QSet<QString>();
	for (const auto &step : _steps) {
		if (step.folder.isEmpty()) ours.insert(made(step));
		else moved.insert(step.folder);
	}
	auto order = QHash<QString, QStringList>();
	for (const auto &one : now.items) order[one.parent].append(one.id);
	// The last move first, so that no folder is put into one that is still in it.
	for (auto i = _steps.crbegin(); i != _steps.crend(); ++i) {
		const auto live = i->folder.isEmpty() ? nullptr : now.with(i->folder);
		const auto old = live ? _base.with(i->folder) : nullptr;
		if (!old) continue;
		const auto outer = now.with(live->parent);
		if (i->moves && outer && key(outer->name) == key(i->parent)) {
			const auto parent = now.with(old->parent) ? old->parent : QString();
			order[live->parent].removeOne(live->id);
			auto &beside = order[parent];
			// Behind the nearest one that stood before it.
			auto place = qsizetype();
			for (const auto &id : _base.inside(old->parent)) {
				if (id == live->id) break;
				place = std::max(place, beside.indexOf(id) + 1);
			}
			beside.insert(place, live->id);
			result.append(placeFolder(live->id, parent, int(place), now.linked(old->tab)));
		}
		const auto less = among(i->add, live->chats, true);
		if (!less.isEmpty()) result.append(folderChats(u"remove", live->id, less));
	}
	for (auto i = _leaving.cbegin(); i != _leaving.cend(); ++i) {
		const auto live = now.with(i.key());
		auto more = live ? among(i.value(), live->chats, false) : QStringList();
		more.removeIf([&](const QString &chat) { return !there(chat); });
		if (!more.isEmpty()) result.append(folderChats(u"add", live->id, more));
	}
	// The innermost first. One that the person has used or renamed since stays, without the chats from here.
	for (auto i = _steps.crbegin(); i != _steps.crend(); ++i) {
		const auto live = i->folder.isEmpty() ? now.with(made(*i)) : nullptr;
		if (!live) continue;
		const auto inner = now.inside(live->id);
		const auto used = live->name != i->name || !among(live->chats, i->add, false).isEmpty()
			|| std::ranges::any_of(inner, [&](const QString &id) { return !ours.contains(id) && !moved.contains(id); });
		if (!used) {
			result.append(QJsonObject{ { u"op"_q, u"delete"_q }, { u"folder_id"_q, live->id } });
			continue;
		}
		const auto less = among(i->add, live->chats, true);
		if (!less.isEmpty()) result.append(folderChats(u"remove", live->id, less));
	}
	return result;
}

}
