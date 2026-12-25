#include "ChatAgent.h"

#include "ChatFindPictureFinish.h"
#include "ChatFindPictureWeb.h"
#include "ChatPictures.h"

#include <QtCore/QFile>

#include <algorithm>
#include <iterator>
#include <memory>

// Pictures for folders, for groups and for the person. The person sees each one: on the card before anybody else does,
// and beside the line that says what was done. Looking for one costs nothing. Generating one does, and is asked about first.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

constexpr auto kSide = 1024;
constexpr auto kSmallest = 48;
constexpr auto kTried = 8; // Of what a search found.
constexpr auto kOne = 12000;
constexpr auto kSearch = 45000;
constexpr auto kAll = 60000;
constexpr auto kPrice = 6000;
constexpr auto kMade = 250000;
constexpr auto kLong = 230000; // The request itself gives up soon after.

// What was started for it ends with it.
struct Job {
	Job() = default;
	~Job() { delete object; }
	Job(const Job &) = delete;
	Job &operator=(const Job &) = delete;

	QObject *const object = new QObject();
};
struct Making {
	~Making() { delete object.data(); }

	QPointer<QObject> object;
};

QJsonObject none() {
	return { { u"kind"_q, u"none"_q } };
}

// A picture as the library has it now, to put it back later. Nothing if it can’t be read.
std::optional<QJsonObject> savedPicture(const QJsonObject &avatar) {
	if (str(avatar, "kind") != u"image") return none();
	auto file = QFile(str(avatar, "path"));
	const auto bytes = file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
	if (bytes.isEmpty()) return std::nullopt;
	return QJsonObject{ { u"kind"_q, u"image"_q }, { u"data_base64"_q, QString::fromLatin1(bytes.toBase64()) } };
}

FoundImage ready(const QImage &image, const QString &from = {}, const QString &cost = {}) {
	auto result = FoundImage{ pictureField(image), {}, from, cost };
	// As small as others get it.
	result.image = QImage::fromData(QByteArray::fromBase64(result.field[u"data_base64"].toString().toLatin1()));
	return result;
}

bool goodPicture(const QImage &image) {
	return std::min(image.width(), image.height()) >= kSmallest && !emptyPicture(image);
}

QString siteOf(const QString &address) {
	const auto host = QUrl(address).host();
	return host.startsWith(u"www."_q) ? host.mid(4) : host;
}

// Their pages show visitors nothing but their own logo.
bool needsSignIn(const QString &address) {
	const auto url = QUrl(address);
	const auto site = siteOf(address);
	return url.path().size() > 1 && (site == u"x.com" || site == u"twitter.com");
}

// Models give more than one source now and then. What the person most likely meant goes first, what costs money last.
QString textOf(const QVariantMap &all, const QString &field) {
	return all.value(field).toString().trimmed();
}

QString line(const QString &text, const FoundImage &picture) {
	auto result = picture.from.isEmpty() ? text : QObject::tr("%1, from %2").arg(text, picture.from);
	if (!picture.cost.isEmpty()) result += u" · "_q + picture.cost;
	return result;
}

QJsonObject told(const FoundImage &picture) {
	auto result = QJsonObject{ { u"done"_q, true }, { u"note"_q, u"The person sees the new picture above your answer."_q } };
	if (!picture.from.isEmpty()) result.insert(u"picture_from"_q, picture.from);
	return result;
}

}

PictureSource ChatAgent::pictureSource(const QVariantMap &all) {
	if (all.value(u"remove"_q).toBool()) return {};
	for (const auto &field : { u"website"_q, u"address"_q }) {
		if (const auto text = textOf(all, field); !text.isEmpty()) return { text, false };
	}
	return { textOf(all, u"search"_q), true };
}

ChatAgent::Task<QImage> ChatWindow::State::Agent::loadPicture(Run run, QString address) {
	const auto job = Job();
	auto wait = Wait<QImage>(run, [at = job.object, address](std::function<void(QImage)> done) {
		PictureWeb::picture(at, address, kSide, kOne, std::move(done));
	}, kOne + 3000, QImage());
	co_return co_await wait;
}

ChatAgent::Task<FoundImage> ChatWindow::State::Agent::findPicture(Run run, QString words, bool onSite) {
	using Found = std::pair<QList<FoundPicture>, bool>;
	auto since = QElapsedTimer();
	since.start();
	// A website in the words of a search is not opened. Only as an address was it asked about.
	const auto what = onSite ? PictureWeb::Search{ .words = words, .query = siteOf(words) + u" logo"_q, .site = words, .openverse = false }
		: PictureWeb::Search{ .words = {}, .query = PictureWeb::simpleQuery(words), .site = {}, .openverse = false };
	const auto job = Job();
	auto wait = Wait<Found>(run, [at = job.object, what](std::function<void(Found)> done) {
		PictureWeb::find(at, what, [done](QList<FoundPicture> found, bool reached) { done({ found, reached }); });
	}, kSearch, Found({}, false));
	const auto found = co_await wait;
	auto tried = 0;
	for (const auto &one : found.first) {
		auto image = one.ready;
		// Only the website itself gives finished ones.
		if (image.isNull() && (onSite || tried == kTried || since.elapsed() > kAll)) continue;
		if (image.isNull()) {
			++tried;
			image = co_await loadPicture(run, one.full);
			if (!goodPicture(image) && one.small != one.full) image = co_await loadPicture(run, one.small);
			if (!goodPicture(image)) continue;
			image = wholePicture(image);
		}
		co_return ready(image, one.site);
	}
	if (onSite) throw Refusal{ u"No usable logo was found on this website. Call this tool again with search set to the name and the word logo. "
		"In your answer, say in a few words where the picture is from."_q };
	throw Refusal{ found.second ? u"No picture was found for this. Try other words, or give the website."_q
		: u"The picture search can’t be reached now. Give a website, or an icon, or tell the person."_q };
}

ChatAgent::Task<FoundImage> ChatWindow::State::Agent::generatePicture(Run run, QString words) {
	const auto key = s->translationKey();
	if (!s->pictureModels) s->pictureModels = new PictureModels(s);
	const auto models = QPointer<PictureModels>(s->pictureModels);
	const auto chosen = [models] {
		const auto id = models ? models->chosen() : QString();
		auto result = Model();
		result.id = result.name = id;
		if (models) for (const auto &one : models->list()) if (one.id == id) result = one;
		return result;
	};
	{
		const auto job = Job();
		auto wait = Wait<bool>(run, [=, at = job.object](std::function<void(bool)> done) {
			const auto look = [=] { if (!chosen().cost.isEmpty()) done(true); };
			connect(models, &PictureModels::changed, at, look);
			models->load();
			look();
		}, kPrice, false);
		(void)co_await wait;
	}
	const auto model = chosen();
	const auto question = std::make_shared<Pause>();
	question->title = tr("Generate this picture?");
	question->detail = words + u"\n\n"_q + (model.cost.isEmpty()
		? tr("%1 makes it. I couldn’t find out what that costs. It is paid from your OpenRouter credit.").arg(model.name)
		: tr("%1 makes it for about %2, paid from your OpenRouter credit.").arg(model.name, model.cost))
		+ u' ' + tr("OpenRouter and the company that runs the model get this description.");
	question->action = tr("Generate");
	const auto reply = co_await hold(run, question);
	if (reply.choice == Pause::kNo) {
		declined = true;
		throw Refusal{ u"The person doesn’t want this. Go on without it."_q };
	}
	const auto making = std::make_shared<Making>();
	auto wait = Wait<MadePicture>(run, [=, id = model.id](std::function<void(MadePicture)> done) {
		if (!models) return done({ .problem = tr("The model didn’t answer. Try again or choose another one.") });
		making->object = models->make(key, id, words, std::move(done));
	}, kMade, MadePicture{ .problem = tr("The model didn’t answer. Try again or choose another one.") });
	auto since = QElapsedTimer();
	since.start();
	generating = true;
	const auto made = co_await wait;
	generating = false;
	if (!made.problem.isEmpty()) {
		const auto late = since.elapsed() > kLong ? u' ' + tr("OpenRouter may still charge for the picture.") : QString();
		throw Refusal{ u"No picture was made. Tell the person why: "_q + made.problem + late };
	}
	co_return ready(made.image, {}, made.cost);
}

ChatAgent::Task<FoundImage> ChatWindow::State::Agent::pictureFrom(Run run, QVariantMap all) {
	const auto page = textOf(all, u"website"_q), direct = textOf(all, u"address"_q);
	if (!page.isEmpty() || !direct.isEmpty()) {
		const auto address = PictureWeb::address(page.isEmpty() ? direct : page);
		if (address.isEmpty()) throw Refusal{ u"This isn’t a public website. Give only its address, such as example.com."_q };
		if (page.isEmpty()) {
			const auto image = co_await loadPicture(run, address);
			if (!image.isNull() && !emptyPicture(image)) co_return ready(wholePicture(image), siteOf(address));
			// The address of a page was given instead.
		}
		if (needsSignIn(address)) {
			throw Refusal{ u"This page shows its picture only to people who are signed in. Call this tool again with the company’s own website, "
				"or with search if you don’t know it. In your answer, say in a few words where the picture is from."_q };
		}
		co_return co_await findPicture(run, address, true);
	}
	if (const auto words = textOf(all, u"search"_q); !words.isEmpty()) co_return co_await findPicture(run, words, false);
	if (const auto icon = textOf(all, u"icon"_q); !icon.isEmpty()) {
		const auto names = pictureIcons();
		const auto at = names.indexOf(icon, 0, Qt::CaseInsensitive);
		if (at < 0) throw Refusal{ u"There is no icon %1. There are: %2."_q.arg(icon, names.join(u", "_q)) };
		const auto color = textOf(all, u"color"_q);
		const auto same = std::ranges::find_if(kPictureColors, [&](const PictureColor &one) { return color == QLatin1String(one.name); });
		co_return ready(iconPicture(int(at), same == std::end(kPictureColors) ? 0 : int(same - std::begin(kPictureColors))));
	}
	const auto words = textOf(all, u"describe"_q);
	if (words.isEmpty()) throw Refusal{ u"Say where the picture comes from: website, search, address, icon or describe."_q };
	co_return co_await generatePicture(run, words);
}

ChatAgent::Task<> ChatWindow::State::Agent::putFolderPicture(Run run, QString folder, QJsonObject picture) {
	(void)co_await call(run, u"set_folder_picture"_q, { { u"folder_id"_q, folder }, { u"picture"_q, picture } });
	auto wait = Wait<bool>(run, [this](std::function<void(bool)> done) { s->loadFolders([done] { done(true); }); }, kOne, false);
	(void)co_await wait;
}

std::optional<QJsonObject> ChatWindow::State::Agent::folderPicture(const QString &folder) const {
	return savedPicture(obj(s->folder(folder), "avatar"));
}

QString ChatWindow::State::Agent::pictureFile(const QString &folder) const {
	return str(obj(s->folder(folder), "avatar"), "path");
}

// One that was chosen since stays. The library makes a new file of a picture that is put back, which is still the same picture.
ChatAgent::Task<> ChatWindow::State::Agent::undoFolderPicture(Run run, QString folder, QString mine, QString was, QJsonObject before) {
	if (s->folder(folder).isEmpty()) throw Refusal{ u"This folder is gone."_q };
	auto same = mine;
	for (auto i = 0; i != 100 && putBackAs.contains(same); ++i) same = putBackAs.value(same);
	if (pictureFile(folder) != same) throw Refusal{ u"The folder has another picture now."_q };
	co_await putFolderPicture(run, folder, before);
	const auto file = pictureFile(folder);
	if (!was.isEmpty() && file != was) putBackAs.insert(was, file);
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::setFolderPicture(Run run, Folder folder, FoundImage next) {
	const auto before = folderPicture(folder.id);
	const auto was = pictureFile(folder.id);
	const auto gone = next.image.isNull();
	co_await putFolderPicture(run, folder.id, next.field);
	auto back = Back();
	if (before) {
		back = [=, this, id = folder.id, mine = pictureFile(folder.id)](Run again) -> ChatAgent::Task<> {
			co_await undoFolderPicture(again, id, mine, was, *before);
		};
	}
	auto result = Outcome{ told(next), gone ? tr("Removed the picture of “%1”").arg(folder.name)
		: line(tr("New picture for “%1”").arg(folder.name), next), back, nullptr };
	if (gone) result.told = QJsonObject{ { u"done"_q, true } };
	result.picture = next.image;
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::changeFolderPicture(Run run, QVariantMap all) {
	const auto folder = folderFor(folders(), all[u"folder"_q].toString());
	auto next = FoundImage();
	if (all.value(u"remove"_q).toBool()) {
		if (obj(s->folder(folder.id), "avatar").isEmpty()) throw Refusal{ u"This folder has no picture."_q };
		next.field = none();
	} else {
		next = co_await pictureFrom(run, all);
	}
	auto result = Prepared();
	result.run = [=, this] { return setFolderPicture(run, folder, next); };
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::changeGroupPicture(Run run, QVariantMap all) {
	const auto chat = refOf(all);
	if (!chat.startsWith(u"group:"_q)) {
		throw Refusal{ linkedRef(chat) ? u"The picture of a chat with a tab can’t be changed from here."_q : u"This chat isn’t a group."_q };
	}
	const auto view = co_await thread(run, chat);
	if (!s->changesGroups || !view[u"features"].toArray().contains(u"picture"_q)) {
		throw Refusal{ u"The person can’t change the picture of this group."_q };
	}
	const auto next = co_await pictureFrom(run, all);
	const auto name = title(chat);
	auto result = Prepared();
	result.title = tr("Change the picture of “%1”?").arg(name);
	result.detail = tr("Everybody in the group sees the new picture.");
	if (!next.from.isEmpty()) result.detail += u' ' + tr("It is from %1.").arg(next.from);
	result.button = tr("Change");
	result.always = false;
	result.picture = next.image;
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		(void)co_await call(run, u"change_group"_q, { { u"group_id"_q, chat.mid(6) }, { u"picture"_q, next.field } });
		auto done = Outcome{ told(next), line(tr("New picture for “%1”").arg(name), next), nullptr, nullptr };
		done.picture = next.image;
		co_return done;
	};
	co_return result;
}

ChatAgent::Task<Prepared> ChatWindow::State::Agent::changeMyPicture(Run run, QVariantMap all) {
	const auto next = co_await pictureFrom(run, all);
	const auto profile = co_await look(run, u"profile"_q, {});
	if (profile.isEmpty()) throw Refusal{ u"The person’s profile isn’t available now."_q };
	const auto before = savedPicture(obj(obj(profile, "picture"), "avatar"));
	auto result = Prepared();
	result.title = tr("Change your picture?");
	result.detail = tr("Your friends see it.");
	if (!next.from.isEmpty()) result.detail += u' ' + tr("It is from %1.").arg(next.from);
	result.button = tr("Change");
	result.always = false;
	result.picture = next.image;
	result.run = [=, this]() -> ChatAgent::Task<Outcome> {
		(void)co_await call(run, u"set_picture"_q, { { u"picture"_q, next.field } });
		auto back = Back();
		if (before) {
			back = [=, this](Run again) -> ChatAgent::Task<> {
				(void)co_await call(again, u"set_picture"_q, { { u"picture"_q, *before } });
			};
		}
		auto done = Outcome{ told(next), line(tr("You have a new picture"), next), back, nullptr };
		done.picture = next.image;
		co_return done;
	};
	co_return result;
}
