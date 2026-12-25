#include "ChatFindPictureWeb.h"

#include "ChatFindPictureFinish.h"
#include "ChatModels.h"
#include "ChatPreview.h"
#include "ChatStyle.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QPointer>
#include <QtCore/QRegularExpression>
#include <QtCore/QThreadPool>
#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtGui/QPainter>
#include <QtNetwork/QHostAddress>
#include <QtNetwork/QHostInfo>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>
#include <QtSvg/QSvgRenderer>

#include <algorithm>
#include <memory>

namespace ChatUi::PictureWeb {
namespace {

constexpr auto kBing = "https://www.bing.com/images/async?q=%1&first=0&count=24&mmasync=1&adlt=strict";
constexpr auto kOpenverse = "https://api.openverse.org/v1/images/?q=%1&page_size=10&license_type=modification";
constexpr auto kClient = "Mozilla/5.0 (compatible; SZChat)";
constexpr auto kPage = 2 * 1024 * 1024;
constexpr auto kPicture = 8 * 1024 * 1024;
constexpr auto kDrawing = 512 * 1024;
constexpr auto kTag = 4000; // Letters of one tag.
constexpr auto kTags = 2000;
constexpr auto kHops = 5;
constexpr auto kLongest = 40000;
constexpr auto kQuery = 60; // Letters.
constexpr auto kQueryWords = 8;
constexpr auto kEnough = 12;
constexpr auto kMost = 20;
constexpr auto kLogoSide = 768;

const auto kNoCase = QRegularExpression::CaseInsensitiveOption;

struct Answer {
	bool fine = false;
	QString address, type;
	QByteArray bytes;
};
using Done = std::function<void(Answer)>;

// Calls once: with what comes in time, or with `late`.
template <typename Value>
std::function<void(Value)> inTime(QObject *job, int wait, Value late, std::function<void(Value)> done) {
	const auto over = std::make_shared<bool>(false);
	const auto once = [=](Value value) {
		if (!std::exchange(*over, true)) done(std::move(value));
	};
	QTimer::singleShot(wait, job, [=] { once(late); });
	return once;
}

// Away from the window. The answer comes back to it.
template <typename Value>
void apart(QObject *job, std::function<Value()> make, std::function<void(Value)> done) {
	const auto guard = QPointer<QObject>(job);
	QThreadPool::globalInstance()->start([=, app = QPointer<QObject>(QCoreApplication::instance())] {
		auto made = make();
		if (app) QMetaObject::invokeMethod(app, [=, made = std::move(made)] { if (guard) done(made); }, Qt::QueuedConnection);
	});
}

// With a VPN, names can lead to stand-in addresses that only the VPN understands. Nobody’s own network has those.
bool isPublic(const QHostAddress &address) {
	auto plain = false;
	const auto four = address.toIPv4Address(&plain);
	if (plain) {
		const auto a = four >> 24, b = four >> 16 & 255, c = four >> 8 & 255;
		return !(a == 0 || a == 10 || a == 127 || a >= 224 || (a == 100 && b >= 64 && b < 128) || (a == 169 && b == 254)
			|| (a == 172 && b >= 16 && b < 32) || (a == 192 && b == 168) || (a == 192 && b == 0 && (c == 0 || c == 2))
			|| (a == 198 && b == 51 && c == 100) || (a == 203 && b == 0 && c == 113));
	}
	const auto six = address.toIPv6Address();
	const auto at = [&](int index) { return int(six[index]); };
	if (at(0) == 0xfc && at(1) == 0) return true;
	// Only global addresses, and none that carries another one inside.
	return (at(0) & 0xe0) == 0x20 && !(at(0) == 0x20 && at(1) == 0x02) && !(at(0) == 0x20 && at(1) == 0x01 && !at(2) && !at(3))
		&& !(at(0) == 0x20 && at(1) == 0x01 && at(2) == 0x0d && at(3) == 0xb8);
}

QNetworkAccessManager *network() {
	static const auto result = new QNetworkAccessManager(QCoreApplication::instance());
	return result;
}

QString resolve(const QString &base, const QString &link) {
	const auto text = link.trimmed();
	if (text.isEmpty() || text.startsWith(u'#')) return {};
	const auto full = QUrl(base).resolved(QUrl(text));
	return full.scheme() == u"https" || full.scheme() == u"http" ? address(full.toString(QUrl::FullyEncoded)) : QString();
}

void open(QObject *job, const QString &from, const QByteArray &accept, int limit, bool cut, int hops, const QString &home, Done done) {
	auto http = plainRequest(from);
	http.setTransferTimeout(15000);
	http.setHeader(QNetworkRequest::UserAgentHeader, QString::fromLatin1(kClient));
	http.setRawHeader("Accept", accept);
	// Qt’s own would name the person’s language.
	http.setRawHeader("Accept-Language", "en");
	const auto reply = network()->get(http);
	QObject::connect(job, &QObject::destroyed, reply, [reply] {
		reply->disconnect();
		reply->abort();
		reply->deleteLater();
	});
	QTimer::singleShot(kLongest, reply, &QNetworkReply::abort);
	const auto kept = std::make_shared<QByteArray>();
	QObject::connect(reply, &QNetworkReply::readyRead, job, [=] {
		kept->append(reply->readAll());
		if (kept->size() > limit) reply->abort();
	});
	QObject::connect(reply, &QNetworkReply::finished, job, [=] {
		reply->deleteLater();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		if (status == 301 || status == 302 || status == 303 || status == 307 || status == 308) {
			const auto next = resolve(from, QString::fromUtf8(reply->rawHeader("Location")));
			if (next.isEmpty() || !hops || (!home.isEmpty() && !within(next, home))) return done({});
			// Looked at again before it is opened.
			const auto host = QUrl(next).host();
			QHostInfo::lookupHost(host, job, [=](const QHostInfo &info) {
				const auto all = info.addresses();
				if (all.isEmpty() || !std::all_of(all.begin(), all.end(), isPublic)) return done({});
				open(job, next, accept, limit, cut, hops - 1, home, done);
			});
			return;
		}
		if (reply->isOpen()) kept->append(reply->readAll());
		const auto large = kept->size() > limit;
		if (status != 200 || (large && !cut) || (!large && reply->error() != QNetworkReply::NoError)) return done({});
		done({ true, from, reply->header(QNetworkRequest::ContentTypeHeader).toString().toLower(), kept->left(limit) });
	});
}

// `cut`: a longer answer is used up to the limit instead of refused. `home`: the site it has to stay on.
void get(QObject *job, const QString &raw, const QByteArray &accept, int limit, bool cut, Done done, const QString &home = {}) {
#ifdef SZCHAT_LOCAL_ONLY
	// Trial copies ask nobody.
	QTimer::singleShot(0, job, [=] { done({}); });
#else
	const auto from = address(raw);
	if (from.isEmpty()) return QTimer::singleShot(0, job, [=] { done({}); }), void();
	// Where the name leads is looked at before anything is said there. Qt remembers it for the connection that follows.
	QHostInfo::lookupHost(QUrl(from).host(), job, [=](const QHostInfo &info) {
		const auto all = info.addresses();
		if (all.isEmpty() || !std::all_of(all.begin(), all.end(), isPublic)) return done({});
		open(job, from, accept, limit, cut, kHops, home, done);
	});
#endif
}

void source(QObject *job, const QString &from, Done done, const QString &home = {}) {
	get(job, from, "text/html,application/json;q=0.9,application/xml;q=0.8,text/plain;q=0.7", kPage, true, std::move(done), home);
}

QImage fitting(const QImage &image, int side) {
	return std::max(image.width(), image.height()) <= side ? image
		: image.scaled(side, side, Qt::KeepAspectRatio, Qt::SmoothTransformation);
}

// Made of shapes only: nothing it names is loaded, and none that would grow without end or take very long is drawn.
QImage drawn(const QByteArray &bytes, int side) {
	static const auto refused = QRegularExpression(u"<!ENTITY|<(?:[\\w.-]+:)?(?:image|foreignObject|pattern|filter|mask)\\b|\\x{0}"_q, kNoCase);
	static const auto use = QRegularExpression(u"<(?:[\\w.-]+:)?use\\b"_q, kNoCase);
	const auto text = QString::fromUtf8(bytes);
	if (bytes.size() > kDrawing || refused.match(text).hasMatch()) return {};
	auto uses = 0;
	for (auto all = use.globalMatch(text); all.hasNext(); all.next()) if (++uses > 20) return {};
	auto drawing = QSvgRenderer(bytes);
	if (!drawing.isValid()) return {};
	const auto natural = drawing.viewBoxF().size().isEmpty() ? QSizeF(drawing.defaultSize()) : drawing.viewBoxF().size();
	if (natural.isEmpty()) return {};
	const auto size = natural.scaled(side, side, Qt::KeepAspectRatio).toSize();
	auto result = QImage(size.expandedTo({ 1, 1 }), QImage::Format_ARGB32_Premultiplied);
	result.fill(Qt::transparent);
	auto p = QPainter(&result);
	p.setRenderHint(QPainter::Antialiasing);
	drawing.render(&p, QRectF(result.rect()));
	return result;
}

// The drawing as it looks by day: what it would change for the night, or take from the page around it, isn’t there.
QByteArray byDay(const QString &svg) {
	auto text = QString();
	text.reserve(svg.size());
	for (auto at = qsizetype(0); at < svg.size();) {
		const auto start = svg.indexOf(u"@media"_q, at);
		auto end = start < 0 ? start : svg.indexOf(u'{', start);
		if (end < 0) {
			text += QStringView(svg).mid(at);
			break;
		}
		text += QStringView(svg).mid(at, start - at);
		for (auto depth = 0; end < svg.size(); ++end) {
			if (svg[end] == u'{') ++depth;
			else if (svg[end] == u'}' && !--depth) break;
		}
		at = end + 1;
	}
	text.replace(u"currentColor"_q, u"#000000"_q, Qt::CaseInsensitive);
	const auto tag = text.indexOf(u"<svg"_q, 0, Qt::CaseInsensitive);
	if (tag >= 0 && !text.mid(tag, text.indexOf(u'>', tag) - tag).contains(u"xmlns="_q)) {
		text.insert(tag + 4, u" xmlns=\"http://www.w3.org/2000/svg\""_q);
	}
	return text.toUtf8();
}

QImage read(const Answer &answer, int side) {
	if (answer.type.contains(u"svg"_q) || answer.bytes.left(1024).contains("<svg")) {
		return answer.bytes.size() > kDrawing ? QImage() : drawn(byDay(QString::fromUtf8(answer.bytes)), side);
	}
	return fitting(ChatPreview::received(answer.bytes), side);
}

QString unescaped(QString text) {
	if (!text.contains(u'&')) return text;
	return text.replace(u"&quot;"_q, u"\""_q).replace(u"&#39;"_q, u"'"_q).replace(u"&#x27;"_q, u"'"_q).replace(u"&#x2F;"_q, u"/"_q)
		.replace(u"&lt;"_q, u"<"_q).replace(u"&gt;"_q, u">"_q).replace(u"&amp;"_q, u"&"_q);
}

QString siteOf(const QString &address) {
	const auto host = QUrl(address).host();
	return host.startsWith(u"www."_q) ? host.mid(4) : host;
}

FoundPicture found(const QString &small, const QString &full, const QString &page) {
	const auto first = address(small), site = siteOf(page);
	return { .small = first.isEmpty() ? full : first, .full = full, .site = site.isEmpty() ? siteOf(full) : site };
}

QList<FoundPicture> readBing(const QString &html, bool *answered) {
	static const auto row = QRegularExpression(u" m=\"(\\{[^\"]*\\})\""_q);
	auto result = QList<FoundPicture>();
	for (auto all = row.globalMatch(html); all.hasNext();) {
		const auto data = QJsonDocument::fromJson(unescaped(all.next().captured(1)).toUtf8()).object();
		const auto full = address(str(data, "murl"));
		if (!full.isEmpty()) result.append(found(str(data, "turl"), full, str(data, "purl")));
	}
	// A question whether a person asks is no answer, and never got around.
	*answered = !result.isEmpty() || !(html.contains(u"captcha"_q, Qt::CaseInsensitive) || html.contains(u"turnstile"_q, Qt::CaseInsensitive));
	return result;
}

QList<FoundPicture> readOpenverse(const QByteArray &bytes) {
	auto result = QList<FoundPicture>();
	for (const auto value : QJsonDocument::fromJson(bytes).object()[u"results"].toArray()) {
		const auto row = value.toObject();
		const auto full = address(str(row, "url"));
		if (!full.isEmpty()) result.append(found(str(row, "thumbnail"), full, str(row, "foreign_landing_url")));
	}
	return result;
}

// A website named in some words, like “logo of example.com”.
QString named(const QString &words) {
	static const auto between = QRegularExpression(u"[\\s,;()“”\"]+"_q);
	static const auto website = QRegularExpression(u"\\A(https?://)?([a-z0-9-]+\\.)+[a-z]{2,}(/\\S*)?\\z"_q, kNoCase);
	for (auto word : words.split(between, Qt::SkipEmptyParts)) {
		while (!word.isEmpty() && u".?!:"_q.contains(word.back())) word.chop(1);
		if (website.match(word).hasMatch()) return address(word);
	}
	return {};
}

// What a website may use as its logo. The lowest rank is the best.
struct Mark {
	QString address;
	int rank = 0;
	QString drawing; // Stands in the page itself.
};

bool isDrawing(const QString &address) {
	return QUrl(address).path().endsWith(u".svg"_q, Qt::CaseInsensitive);
}

int widest(const QString &sizes) {
	auto result = 0;
	for (const auto &size : sizes.toLower().split(u' ')) result = std::max(result, size.section(u'x', 0, 0).toInt());
	return result;
}

int iconRank(const QString &address, int side, bool large) {
	return isDrawing(address) ? 0 : (side >= 180 || large) ? 20 - std::min(side, 512) / 64 : 40;
}

struct Page {
	QList<Mark> marks;
	QString manifest;
};

// Its icons, its preview, and pictures or drawings that call themselves its logo. A stranger wrote this page: it is gone
// through once, however it is made, and away from the window.
Page readPage(const QString &base, const QString &html) {
	static const auto field = QRegularExpression(
		u"(?<![a-z:_-])([a-z:_-]++)\\s*+=\\s*+(?:\"([^\"]*+)\"|'([^']*+)'|([^\\s\"'>]++))"_q, kNoCase);
	auto page = Page();
	auto &result = page.marks;
	const auto add = [&](const QString &link, auto rank) {
		const auto target = resolve(base, link);
		if (!target.isEmpty()) result.append({ target, rank(target) });
	};
	auto tags = 0;
	auto close = qsizetype(-1);
	for (auto open = html.indexOf(u'<'); open >= 0 && tags < kTags; open = html.indexOf(u'<', open + 1)) {
		const auto name = QStringView(html).mid(open + 1, 5);
		const auto kind = name.startsWith(u"link", Qt::CaseInsensitive) ? u"link"_q : name.startsWith(u"meta", Qt::CaseInsensitive) ? u"meta"_q
			: name.startsWith(u"img", Qt::CaseInsensitive) ? u"img"_q : QString();
		if (kind.isEmpty()) continue;
		if (close < open) close = html.indexOf(u'>', open);
		if (close < 0) break;
		if (close - open > kTag) continue;
		++tags;
		auto fields = QHash<QString, QString>();
		for (auto each = field.globalMatch(html.mid(open, close - open)); each.hasNext() && fields.size() < 40;) {
			const auto one = each.next();
			const auto name = one.captured(1).toLower();
			if (!fields.contains(name)) fields.insert(name, unescaped(one.captured(2) + one.captured(3) + one.captured(4)));
		}
		if (kind == u"link") {
			const auto rel = fields.value(u"rel"_q).toLower();
			if (page.manifest.isEmpty() && rel.split(u' ').contains(u"manifest"_q)) page.manifest = resolve(base, fields.value(u"href"_q));
			const auto apple = rel.contains(u"apple-touch-icon"_q);
			if (!apple && !rel.split(u' ').contains(u"icon"_q)) continue;
			const auto side = widest(fields.value(u"sizes"_q));
			add(fields.value(u"href"_q), [&](const QString &target) { return iconRank(target, side, apple || target.contains(u"apple"_q)); });
		} else if (kind == u"meta") {
			if (fields.value(u"property"_q) != u"og:image" && fields.value(u"name"_q) != u"twitter:image") continue;
			add(fields.value(u"content"_q), [](const QString &target) {
				return target.contains(u"logo"_q, Qt::CaseInsensitive) ? 32 : target.contains(u"/profile_images/"_q) ? 1 : 60;
			});
		} else {
			auto logo = false;
			for (const auto &name : { u"src"_q, u"alt"_q, u"class"_q, u"id"_q }) logo |= fields.value(name).contains(u"logo"_q, Qt::CaseInsensitive);
			if (!logo) continue;
			auto link = fields.value(u"src"_q);
			if (link.trimmed().isEmpty() || link.startsWith(u"data:"_q)) link = fields.value(u"data-src"_q);
			if (link.isEmpty()) link = fields.value(u"srcset"_q).section(u',', 0, 0).trimmed().section(u' ', 0, 0);
			// The site’s own logo stands near the top. Those further down are often its customers’.
			const auto late = open > html.size() / 4 ? 10 : 0;
			add(link, [&](const QString &target) { return (isDrawing(target) ? 25 : 30) + late; });
		}
	}
	// Where a page names none, browsers look here too.
	add(u"/favicon.ico"_q, [](const QString &) { return 41; });
	auto at = qsizetype(0);
	for (auto count = 0; count < 3;) {
		const auto open = html.indexOf(u"<svg"_q, at, Qt::CaseInsensitive);
		if (open < 0 || open > html.size() / 2) break;
		const auto close = html.indexOf(u"</svg>"_q, open, Qt::CaseInsensitive);
		if (close < 0) break;
		at = close + 6;
		if (at - open > 100000) continue;
		const auto from = std::max<qsizetype>(0, open - 300);
		const auto around = html.mid(from, html.indexOf(u'>', open) - from).toLower();
		if (!around.contains(u"logo"_q) && !around.contains(u"brand"_q)) continue;
		result.append({ base, 26 + count++, html.mid(open, at - open) });
	}
	return page;
}

// The icons in the page’s manifest, usually the largest there are.
void listed(QObject *job, const QString &target, std::function<void(QList<Mark>)> done) {
	if (target.isEmpty()) return done({});
	source(job, target, inTime<Answer>(job, 6000, {}, [=](const Answer &answer) {
		auto result = QList<Mark>();
		for (const auto value : QJsonDocument::fromJson(answer.bytes).object()[u"icons"].toArray()) {
			const auto icon = value.toObject();
			const auto from = resolve(target, str(icon, "src"));
			if (from.isEmpty() || str(icon, "purpose").contains(u"monochrome"_q) || result.size() == 20) continue;
			result.append({ from, iconRank(from, widest(str(icon, "sizes")), false) + 1 });
		}
		done(result);
	}));
}

// The search sites get a few words, never a whole description.
QString fewWords(const QString &query) {
	auto result = query.simplified();
	if (result.size() > kQuery) {
		const auto gap = result.lastIndexOf(u' ', kQuery);
		result.truncate(gap > 0 ? gap : kQuery);
	}
	return result.section(u' ', 0, kQueryWords - 1);
}

void loadMarks(QObject *job, const QString &from, QList<Mark> all, std::function<void(QList<FoundPicture>, bool)> done) {
	auto best = QList<Mark>();
	auto known = QSet<QString>();
	std::stable_sort(all.begin(), all.end(), [](const Mark &a, const Mark &b) { return a.rank < b.rank; });
	for (const auto &mark : all) {
		const auto key = mark.drawing.isEmpty() ? mark.address : mark.drawing;
		if (best.size() == 10 || known.contains(key)) continue;
		known.insert(key);
		best.append(mark);
	}
	struct Loaded {
		QList<QPair<int, FoundPicture>> found;
		qsizetype left = 0;
	};
	const auto loaded = std::make_shared<Loaded>();
	loaded->left = best.size();
	for (const auto &mark : best) {
		const auto take = [=](const QImage &image) {
			const auto side = std::max(image.width(), image.height());
			// Too small to be sharp comes last, whatever it is.
			if (side >= 32) loaded->found.append({ mark.rank + (side < 120 ? 100 : 0),
				{ mark.address, mark.address, siteOf(from), wholePicture(image) } });
			if (--loaded->left) return;
			std::stable_sort(loaded->found.begin(), loaded->found.end(), [](const auto &a, const auto &b) { return a.first < b.first; });
			auto result = QList<FoundPicture>();
			for (const auto &one : loaded->found.mid(0, 4)) result.append(one.second);
			done(result, true);
		};
		if (mark.drawing.isEmpty()) picture(job, mark.address, kLogoSide, 12000, take);
		else apart<QImage>(job, [=] { return drawn(byDay(mark.drawing), kLogoSide); }, take);
	}
}

// The logos that a website shows of itself, ready for a round picture. The best first.
void onSite(QObject *job, const QString &site, std::function<void(QList<FoundPicture>, bool)> done) {
	const auto from = address(site);
	source(job, from, [=](const Answer &page) {
		if (!page.fine) {
			// Some let nobody but browsers read their pages, and still give away their icon.
			picture(job, u"https://%1/apple-touch-icon.png"_q.arg(QUrl(from).host()), kLogoSide, 12000, [=](const QImage &icon) {
				if (icon.isNull()) return done({}, false);
				done({ { from, from, siteOf(from), wholePicture(icon) } }, true);
			});
			return;
		}
		apart<Page>(job, [=] { return readPage(page.address, QString::fromUtf8(page.bytes)); }, [=](const Page &read) {
			listed(job, read.manifest, [=](const QList<Mark> &more) { loadMarks(job, from, read.marks + more, done); });
		});
	});
}

}

bool within(const QString &address, const QString &site) {
	const auto host = QUrl(address).host().toLower();
	return host == site || host.endsWith(u'.' + site);
}

QString address(const QString &text) {
	static const auto letter = QRegularExpression(u"\\p{L}"_q);
	auto raw = text.trimmed();
	if (raw.isEmpty() || raw.size() > 2000) return {};
	if (!raw.contains(u"://"_q)) raw.prepend(u"https://"_q);
	auto url = QUrl(raw);
	if (url.scheme() == u"http") url.setScheme(u"https"_q);
	auto host = url.host(QUrl::FullyEncoded).toLower();
	while (host.endsWith(u'.')) host.chop(1);
	if (!url.isValid() || url.scheme() != u"https" || !url.userInfo().isEmpty() || (url.port() != -1 && url.port() != 443)) return {};
	// Names only. A number could be a device at home, written in one of many ways.
	const auto last = host.section(u'.', -1);
	if (!host.contains(u'.') || host.contains(u':') || !letter.match(last).hasMatch()) return {};
	static const auto inside = QStringList{ u"local"_q, u"localhost"_q, u"internal"_q, u"lan"_q, u"home"_q, u"arpa"_q, u"test"_q, u"invalid"_q, u"onion"_q };
	if (inside.contains(last)) return {};
	url.setHost(host);
	url.setPort(-1);
	url.setFragment({});
	if (url.path().isEmpty()) url.setPath(u"/"_q);
	return url.toString(QUrl::FullyEncoded);
}

// “Logo of X from its website” finds texts about logos. “X logo” finds the logo.
QString simpleQuery(const QString &words) {
	static const auto source = QRegularExpression(u"\\s+(from|on) (its|their|the)( own| official)? (web ?site|homepage|page)\\.?$"_q, kNoCase);
	static const auto logo = QRegularExpression(u"^(?:the )?(logo|icon) (?:of|from|for) (.+)$"_q, kNoCase);
	const auto text = words.trimmed().remove(source);
	const auto match = logo.match(text);
	return match.hasMatch() ? match.captured(2) + u' ' + match.captured(1) : text;
}

void picture(QObject *job, const QString &from, int side, int wait, std::function<void(QImage)> done) {
	const auto give = inTime<QImage>(job, wait, {}, std::move(done));
	get(job, from, "image/*", kPicture, false, [=](const Answer &answer) {
		if (!answer.fine) return give({});
		apart<QImage>(job, [=] { return read(answer, side); }, give);
	});
}

void find(QObject *job, const Search &what, std::function<void(QList<FoundPicture>, bool)> done) {
	// A website that the person names leads straight there. No model has to guess it.
	const auto typed = named(what.words);
	const auto official = address(what.site);
	const auto site = typed.isEmpty() ? official : typed;
	const auto query = !what.query.isEmpty() ? what.query
		: !typed.isEmpty() && !what.words.trimmed().contains(u' ') ? siteOf(typed) + u" logo"_q : simpleQuery(what.words);
	const auto coded = QString::fromLatin1(QUrl::toPercentEncoding(fewWords(query)));

	struct One {
		QList<FoundPicture> found;
		bool there = false, reached = false;
	};
	struct All {
		One site, searched, free;
		bool over = false, waiting = false;
	};
	const auto all = std::make_shared<All>();
	const auto look = [=] {
		if (all->over || !all->site.there || !all->searched.there) return;
		auto found = all->site.found + all->searched.found;
		// Mostly photos: only where the others gave little.
		if (found.size() < kEnough) {
			if (!all->free.there) return;
			found += all->free.found;
		}
		all->over = true;
		auto result = QList<FoundPicture>();
		auto known = QSet<QString>();
		for (const auto &one : found) {
			const auto key = one.full + (one.ready.isNull() ? QString() : QString::number(pictureMark(one.ready)));
			if (result.size() == kMost || known.contains(key)) continue;
			known.insert(key);
			result.append(one);
		}
		done(result, !result.isEmpty() || all->site.reached || all->searched.reached || all->free.reached);
	};
	const auto check = [=] {
		look();
		if (all->over || all->waiting || !all->site.there || !all->searched.there) return;
		all->waiting = true;
		QTimer::singleShot(all->site.found.isEmpty() && all->searched.found.isEmpty() ? 10000 : 3000, job, [=] {
			all->free.there = true;
			look();
		});
	};
	const auto into = [=](One All::*place) {
		return [=](const One &one) {
			auto &mine = (*all).*place;
			if (mine.there) return;
			mine = one;
			mine.there = true;
			check();
		};
	};
	if (site.isEmpty()) {
		all->site.there = true;
	} else {
		const auto give = inTime<One>(job, typed.isEmpty() ? 12000 : 25000, {}, into(&All::site));
		onSite(job, site, [=](const QList<FoundPicture> &found, bool reached) {
			if (!found.isEmpty() || official.isEmpty() || official == site) return give({ found, true, reached });
			// “Node.js” only looks like a website.
			onSite(job, official, [=](const QList<FoundPicture> &found, bool reached) { give({ found, true, reached }); });
		});
	}
	const auto searched = inTime<One>(job, 12000, {}, into(&All::searched));
	source(job, QString::fromLatin1(kBing).arg(coded), [=](const Answer &answer) {
		auto reached = answer.fine;
		const auto found = answer.fine ? readBing(QString::fromUtf8(answer.bytes), &reached) : QList<FoundPicture>();
		searched({ found, true, reached });
	}, u"bing.com"_q);
	if (!what.openverse) {
		all->free.there = true;
		return;
	}
	const auto free = into(&All::free);
	source(job, QString::fromLatin1(kOpenverse).arg(coded), [=](const Answer &answer) {
		free({ readOpenverse(answer.bytes), true, answer.fine });
	}, u"api.openverse.org"_q);
}

}
