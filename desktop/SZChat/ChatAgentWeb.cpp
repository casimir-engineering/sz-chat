#include "ChatAgentWeb.h"
#include "ChatFindPictureWeb.h"

#include "DesktopPch.h"

#include <QtCore/QElapsedTimer>
#include <QtCore/QHash>
#include <QtCore/QPointer>
#include <QtCore/QRegularExpression>
#include <QtCore/QSet>
#include <QtCore/QStringDecoder>
#include <QtCore/QThreadPool>
#include <QtCore/QUrlQuery>
#include <QtGui/QTextDocumentFragment>
#include <QtNetwork/QHostInfo>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>

#include <algorithm>
#include <memory>
#include <optional>

namespace ChatAgent {
namespace {

constexpr auto kLargest = 2 * 1024 * 1024; // Of a longer page only the beginning is read.
constexpr auto kHops = 5;
constexpr auto kPatience = 20000;
constexpr auto kHits = 8;
constexpr auto kLinks = 400;
constexpr auto kPictures = 25;
constexpr auto kAnchors = 2000;
constexpr auto kWords = 200000;

// Away from the window, as others wrote what is read there. The answer comes back to it.
template <typename Value>
Wait<Value> apart(RunPtr run, std::function<Value()> make, int most) {
	return Wait<Value>(run, [make = std::move(make)](std::function<void(Value)> done) {
		QThreadPool::globalInstance()->start([make, done = std::move(done), app = QPointer<QObject>(QCoreApplication::instance())]() mutable {
			auto made = make();
			if (app) QMetaObject::invokeMethod(app, [done = std::move(done), made = std::move(made)] { done(made); }, Qt::QueuedConnection);
		});
	}, most);
}

struct Got {
	int status = 0; // 0: it can’t be reached.
	QString type, target;
	QByteArray bytes;
};

// The request ends with the wait for it.
struct Open {
	QPointer<QNetworkReply> reply;

	explicit Open(QNetworkReply *started) : reply(started) {}
	~Open() {
		if (!reply) return;
		reply->disconnect();
		reply->abort();
		reply->deleteLater();
	}
	Open(const Open &) = delete;
	Open &operator=(const Open &) = delete;
};

bool isPublic(const QHostAddress &address) {
	auto four = false;
	const auto number = address.toIPv4Address(&four);
	if (four) {
		const auto within = [&](quint32 base, int bits) { return (number >> (32 - bits)) == (base >> (32 - bits)); };
		// 198.18.0.0/15 stays: a VPN hands those out in place of the real ones.
		return !within(0x00000000, 8) && !within(0x0A000000, 8) && !within(0x7F000000, 8) && !within(0x64400000, 10)
			&& !within(0xA9FE0000, 16) && !within(0xAC100000, 12) && !within(0xC0A80000, 16) && !within(0xC0000000, 24)
			&& !within(0xC0000200, 24) && !within(0xC6336400, 24) && !within(0xCB007100, 24) && number < 0xE0000000;
	}
	const auto b = address.toIPv6Address();
	if (b[0] == 0xfc && !b[1]) return true; // The same from a VPN.
	// Only global ones, and none with an older address inside.
	return (b[0] & 0xe0) == 0x20 && !(b[0] == 0x20 && b[1] == 0x02) && !(b[0] == 0x20 && b[1] == 0x01 && !b[2] && !b[3])
		&& !(b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8);
}

// Goes to the very address that was looked at. The site is still checked, and asked for, by its name.
QNetworkRequest requestFor(const QUrl &page, const QHostAddress &place) {
	const auto name = page.host(QUrl::FullyEncoded);
	auto direct = page;
	direct.setHost(place.toString());
	auto http = QNetworkRequest(direct);
	http.setPeerVerifyName(name);
	http.setRawHeader("Host", name.toLatin1());
	http.setRawHeader("User-Agent", "Mozilla/5.0 (compatible; SZChat)");
	http.setRawHeader("Accept", "text/html,application/xhtml+xml,text/plain;q=0.8");
	http.setRawHeader("Accept-Language", "*"); // Otherwise it would tell the person’s own.
	http.setAttribute(QNetworkRequest::Http2AllowedAttribute, false); // It would name the number instead of the site.
	http.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::ManualRedirectPolicy);
	http.setAttribute(QNetworkRequest::CookieLoadControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::CookieSaveControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::AuthenticationReuseAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
	http.setAttribute(QNetworkRequest::CacheSaveControlAttribute, false);
	return http;
}

// A link on a page, as an address that may be opened.
QString resolved(const QString &page, const QString &link) {
	const auto clean = link.trimmed();
	if (clean.isEmpty() || clean.startsWith(u'#')) return {};
	const auto full = QUrl(page).resolved(QUrl(clean));
	return full.scheme() == u"https" || full.scheme() == u"http" ? Web::address(full.toString(QUrl::FullyEncoded)) : QString();
}

QString decoded(const QByteArray &bytes, const QString &type) {
	static const auto known = QRegularExpression(u"charset=[\"']?([A-Za-z0-9_:.-]+)"_q, QRegularExpression::CaseInsensitiveOption);
	auto name = known.match(type);
	if (!name.hasMatch()) name = known.match(QString::fromLatin1(bytes.left(2048)));
	if (name.hasMatch()) {
		auto decoder = QStringDecoder(name.captured(1).toLatin1().constData());
		if (decoder.isValid()) return decoder.decode(bytes);
	}
	return QString::fromUtf8(bytes);
}

// Signs such as &amp; by themselves. Each is worked out once, so that a page full of them costs no more than its length.
QString withoutEntities(const QString &text) {
	if (!text.contains(u'&')) return text;
	static const auto sign = QRegularExpression(u"&(?:[A-Za-z][A-Za-z0-9]{1,31}|#[0-9]{1,7}|#[xX][0-9A-Fa-f]{1,6});"_q);
	auto known = QHash<QString, QString>();
	auto result = QString();
	auto last = qsizetype();
	for (auto i = sign.globalMatch(text); i.hasNext();) {
		const auto match = i.next();
		const auto name = match.captured();
		result += QStringView(text).mid(last, match.capturedStart() - last);
		last = match.capturedEnd();
		if (!known.contains(name)) {
			if (known.size() == 500) {
				result += name;
				continue;
			}
			known.insert(name, QTextDocumentFragment::fromHtml(name).toPlainText());
		}
		result += known.value(name);
	}
	result += QStringView(text).mid(last);
	return result;
}

// The words of a piece of a page, without the signs it is written with. Lines stay lines.
QString readable(QString text) {
	text.remove(QChar(0));
	text = withoutEntities(text);
	auto lines = QStringList();
	for (const auto &line : text.split(u'\n')) if (const auto one = line.simplified(); !one.isEmpty()) lines.append(one);
	return lines.join(u'\n');
}

QString inOneLine(const QString &text) {
	return readable(text).simplified();
}

struct Mark {
	QString name;
	bool closing = false;
	QHash<QString, QString> values;
	qsizetype end = 0;
};

// The tag at `start`, read by hand: a broken page must not cost more than its length.
std::optional<Mark> markAt(const QString &html, qsizetype start) {
	const auto size = html.size();
	auto at = start + 1;
	auto result = Mark();
	if (at < size && html[at] == u'/') {
		result.closing = true;
		++at;
	}
	const auto from = at;
	while (at < size && (html[at].isLetterOrNumber() || html[at] == u'-' || html[at] == u':')) ++at;
	if (at == from) return std::nullopt;
	result.name = html.mid(from, at - from).toLower();
	const auto apart = [&](qsizetype place) { return html[place].isSpace() || html[place] == u'>'; };
	while (at < size && html[at] != u'>') {
		if (html[at].isSpace() || html[at] == u'/' || html[at] == u'=') {
			++at;
			continue;
		}
		const auto key = at;
		while (at < size && !apart(at) && html[at] != u'=' && html[at] != u'/') ++at;
		const auto field = html.mid(key, at - key).toLower();
		while (at < size && html[at].isSpace()) ++at;
		auto value = QString();
		if (at < size && html[at] == u'=') {
			++at;
			while (at < size && html[at].isSpace()) ++at;
			if (at < size && (html[at] == u'"' || html[at] == u'\'')) {
				auto close = html.indexOf(html[at], at + 1);
				if (close < 0) close = size;
				value = html.mid(at + 1, close - at - 1);
				at = std::min(close + 1, size);
			} else {
				const auto open = at;
				while (at < size && !apart(at)) ++at;
				value = html.mid(open, at - open);
			}
		}
		if (result.values.size() < 40 && !result.values.contains(field)) result.values.insert(field, value);
	}
	result.end = std::min(at + 1, size);
	return result;
}

WebPage readPage(const QString &address, const QString &html) {
	static const auto silent = QSet<QString>{ u"script"_q, u"style"_q, u"noscript"_q, u"svg"_q, u"template"_q, u"iframe"_q };
	static const auto breaks = QSet<QString>{ u"p"_q, u"br"_q, u"div"_q, u"li"_q, u"tr"_q, u"h1"_q, u"h2"_q, u"h3"_q, u"h4"_q, u"h5"_q,
		u"h6"_q, u"section"_q, u"article"_q, u"header"_q, u"footer"_q, u"ul"_q, u"ol"_q, u"table"_q, u"blockquote"_q };
	auto result = WebPage{ address, {}, {}, {} };
	auto words = QString();
	auto seen = QSet<QString>();
	auto link = QString();
	auto linkFrom = qsizetype();
	auto anchors = 0;
	const auto size = html.size();
	for (auto at = qsizetype(); at < size;) {
		auto open = html.indexOf(u'<', at);
		if (open < 0) open = size;
		// A line break in the source means nothing on the page.
		if (words.size() < kWords) words += html.mid(at, open - at).replace(u'\n', u' ');
		if (open == size) break;
		if (QStringView(html).mid(open).startsWith(u"<!--")) {
			const auto close = html.indexOf(u"-->"_q, open + 4);
			at = close < 0 ? size : close + 3;
			continue;
		}
		if (open + 1 < size && (html[open + 1] == u'!' || html[open + 1] == u'?')) {
			const auto close = html.indexOf(u'>', open);
			at = close < 0 ? size : close + 1;
			continue;
		}
		const auto tag = markAt(html, open);
		if (!tag) {
			at = open + 1;
			continue;
		}
		at = tag->end;
		if (!tag->closing && (tag->name == u"title" || silent.contains(tag->name))) {
			auto close = html.indexOf(u"</"_q + tag->name, at, Qt::CaseInsensitive);
			if (close < 0) close = size;
			if (tag->name == u"title" && result.title.isEmpty()) result.title = inOneLine(html.mid(at, std::min(close - at, qsizetype(2000)))).left(300);
			at = close;
			continue;
		}
		if (tag->name == u"a") {
			if (!tag->closing) {
				const auto target = tag->values.value(u"href"_q);
				link = ++anchors > kAnchors || target.size() > 2000 ? QString() : resolved(address, inOneLine(target));
				linkFrom = words.size();
			} else if (!link.isEmpty()) {
				const auto label = inOneLine(words.mid(linkFrom, 1000)).left(120);
				if (!label.isEmpty() && result.links.size() < kLinks && !seen.contains(link)) {
					seen.insert(link);
					result.links.append({ label, link, {} });
				}
				link.clear();
			}
		}
		if (tag->name == u"img" && !tag->closing && result.pictures.size() < kPictures) {
			auto source = tag->values.value(u"src"_q);
			// Those that are loaded later stand somewhere else.
			if (source.isEmpty() || source.startsWith(u"data:"_q)) source = tag->values.value(u"data-src"_q);
			const auto picture = source.isEmpty() || source.size() > 500 ? QString() : resolved(address, inOneLine(source));
			if (!picture.isEmpty() && !seen.contains(picture)) {
				seen.insert(picture);
				result.pictures.append({ inOneLine(tag->values.value(u"alt"_q).left(500)).left(120), picture, {} });
			}
		}
		if (breaks.contains(tag->name) && !words.endsWith(u'\n')) words += u'\n';
	}
	result.text = readable(words);
	return result;
}

// The part between the end of the first tag after `sign` and `end`.
QString between(const QString &html, const QString &sign, const QString &end) {
	static const auto tags = QRegularExpression(u"<[^>]*>"_q);
	auto from = html.indexOf(sign);
	if (from >= 0) from = html.indexOf(u'>', from + sign.size());
	if (from < 0) return {};
	auto to = html.indexOf(end, from);
	if (to < 0) to = html.size();
	return inOneLine(html.mid(from + 1, to - from - 1).remove(tags));
}

QString hrefIn(const QString &html) {
	static const auto href = QRegularExpression(u"href=\"([^\"]+)\""_q);
	return inOneLine(href.match(html).captured(1));
}

void take(QList<WebLink> &hits, const QString &label, const QString &address, const QString &text) {
	if (address.isEmpty() || hits.size() == kHits) return;
	if (std::ranges::any_of(hits, [&](const WebLink &one) { return one.address == address; })) return;
	hits.append({ label, address, text.left(400) });
}

QList<WebLink> firstHits(const QString &html) {
	auto result = QList<WebLink>();
	const auto parts = html.split(u"result__a\""_q);
	for (const auto &part : parts.mid(1, 50)) {
		auto href = hrefIn(part);
		if (href.startsWith(u"//")) href.prepend(u"https:"_q);
		const auto target = QUrlQuery(QUrl(href)).queryItemValue(u"uddg"_q, QUrl::FullyDecoded);
		const auto address = Web::address(target.isEmpty() ? href : target);
		// Advertisements lead through the search site itself.
		if (QUrl(address).host().endsWith(u"duckduckgo.com")) continue;
		take(result, between(u"<a "_q + part, u"<a "_q, u"</a>"_q), address, between(part, u"result__snippet"_q, u"</a>"_q));
	}
	return result;
}

QList<WebLink> secondHits(const QString &html) {
	auto result = QList<WebLink>();
	const auto parts = html.split(u"<li class=\"b_algo\""_q);
	for (const auto &part : parts.mid(1, 50)) {
		const auto heading = part.mid(std::max(part.indexOf(u"<h2"_q), qsizetype())).section(u"</h2>"_q, 0, 0);
		const auto href = hrefIn(heading);
		const auto hidden = QUrlQuery(QUrl(href)).queryItemValue(u"u"_q);
		const auto target = hidden.startsWith(u"a1")
			? QString::fromUtf8(QByteArray::fromBase64(hidden.mid(2).toLatin1(), QByteArray::Base64UrlEncoding)) : href;
		const auto address = Web::address(target);
		if (QUrl(address).host().endsWith(u"bing.com") && QUrl(address).path().startsWith(u"/ck/")) continue;
		take(result, between(heading, u"<a"_q, u"</a>"_q), address, between(part, u"<p"_q, u"</p>"_q));
	}
	return result;
}

}

Web::Web(QObject *parent) : _network(new QNetworkAccessManager(parent)) {
}

QString Web::address(const QString &raw) {
	auto text = raw.trimmed();
	if (text.isEmpty() || text.size() > 2000) return {};
	static const auto scheme = QRegularExpression(u"^[A-Za-z][A-Za-z0-9+.-]*://"_q);
	if (!scheme.match(text).hasMatch()) text.prepend(u"https://"_q);
	auto url = QUrl(text);
	if (url.scheme() == u"http") url.setScheme(u"https"_q);
	if (!url.isValid() || url.scheme() != u"https" || !url.userInfo().isEmpty() || (url.port() != -1 && url.port() != 443)) return {};
	auto host = url.host(QUrl::FullyEncoded).toLower();
	while (host.endsWith(u'.')) host.chop(1);
	// Names only. A number could be a device at home, written in one of many ways.
	const auto last = host.section(u'.', -1);
	if (!host.contains(u'.') || host.contains(u':') || last.isEmpty() || !last.front().isLetter()) return {};
	for (const auto &own : { u"local"_q, u"localhost"_q, u"internal"_q, u"lan"_q, u"home"_q, u"arpa"_q, u"test"_q, u"invalid"_q, u"onion"_q }) {
		if (last == own) return {};
	}
	url.setHost(host);
	url.setPort(-1);
	url.setFragment({});
	if (url.path().isEmpty()) url.setPath(u"/"_q);
	return url.toString(QUrl::FullyEncoded);
}

Task<Web::Answer> Web::get(RunPtr run, QString raw, int patience, QString home) {
	auto next = address(raw);
	if (next.isEmpty()) throw Refusal{ u"This address can’t be opened. Only public https pages can."_q };
	auto since = QElapsedTimer();
	since.start();
	const auto left = [&] { return std::max(patience - int(since.elapsed()), 1); };
	for (auto hop = 0; hop <= kHops; ++hop) {
		const auto url = QUrl(next);
		const auto host = url.host(QUrl::FullyEncoded);
		auto find = Wait<QHostInfo>(run, [host](std::function<void(QHostInfo)> done) {
			QHostInfo::lookupHost(host, qApp, [done](const QHostInfo &info) { done(info); });
		}, left(), QHostInfo());
		const auto info = co_await find;
		auto places = info.addresses();
		if (places.isEmpty()) throw Refusal{ u"%1 can’t be found."_q.arg(host) };
		if (!std::ranges::all_of(places, isPublic)) throw Refusal{ u"%1 isn’t a public website."_q.arg(host) };
		std::ranges::stable_partition(places, [](const QHostAddress &one) { return one.protocol() == QHostAddress::IPv4Protocol; });
		auto got = Got();
		for (const auto &place : places.mid(0, 3)) {
			const auto open = Open(_network->get(requestFor(url, place)));
			auto wait = Wait<Got>(run, [reply = open.reply.data()](std::function<void(Got)> done) {
				const auto bytes = std::make_shared<QByteArray>();
				const auto finish = [=] {
					const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
					done({ status, QString::fromLatin1(reply->rawHeader("Content-Type")).toLower(),
						QString::fromUtf8(reply->rawHeader("Location")), *bytes });
				};
				QObject::connect(reply, &QNetworkReply::readyRead, reply, [=] {
					bytes->append(reply->read(kLargest - bytes->size()));
					if (bytes->size() >= kLargest) finish();
				});
				QObject::connect(reply, &QNetworkReply::finished, reply, finish);
			}, left(), Got{ -1, {}, {}, {} });
			got = co_await wait;
			if (got.status) break;
		}
		if (got.status < 0) throw Refusal{ u"%1 took too long to answer."_q.arg(host) };
		if (!got.status) throw Refusal{ u"%1 can’t be reached."_q.arg(host) };
		if (got.status == 200) co_return Answer{ next, got.type, got.bytes };
		if (got.status == 301 || got.status == 302 || got.status == 303 || got.status == 307 || got.status == 308) {
			next = resolved(next, got.target);
			if (next.isEmpty()) throw Refusal{ u"%1 leads to an address that can’t be opened."_q.arg(host) };
			if (!home.isEmpty() && !ChatUi::PictureWeb::within(next, home)) throw Refusal{ u"%1 sent this elsewhere."_q.arg(host) };
			continue;
		}
		throw Refusal{ (got.status == 404 || got.status == 410 ? u"%1 has no such page."_q
			: got.status == 401 || got.status == 403 || got.status == 429 ? u"%1 doesn’t let apps read this page."_q
			: u"%1 didn’t answer properly."_q).arg(host) };
	}
	throw Refusal{ u"This address leads in circles."_q };
}

Task<WebPage> Web::page(RunPtr run, QString address) {
	const auto answer = co_await get(run, address, kPatience);
	const auto &type = answer.type;
	if (!type.isEmpty() && !type.startsWith(u"text/") && !type.contains(u"html"_q) && !type.contains(u"xml"_q)) {
		throw Refusal{ u"This isn’t a page that can be read."_q };
	}
	auto read = apart<WebPage>(run, [answer] {
		const auto text = decoded(answer.bytes, answer.type);
		return answer.type.contains(u"text/plain"_q) ? WebPage{ answer.address, {}, text.left(kWords), {} } : readPage(answer.address, text);
	}, kPatience);
	const auto page = co_await read;
	co_return page;
}

// Some words, such as “!w”, make a search site send all of them on to another website. That is not followed.
// Where the first search site can’t be reached at all, nobody has to wait for it more than once.
Task<QList<WebLink>> Web::search(RunPtr run, QString words) {
	const auto query = QString::fromLatin1(QUrl::toPercentEncoding(words.trimmed().left(300)));
	auto answered = false;
	for (auto i = 0; i != 2; ++i) {
		const auto second = _second != (i == 1);
		using Found = std::pair<QList<WebLink>, bool>;
		auto found = Found();
		try {
			const auto answer = co_await get(run, (second ? u"https://www.bing.com/search?q="_q : u"https://html.duckduckgo.com/html/?q="_q) + query,
				i ? kPatience : 6000, second ? u"bing.com"_q : u"duckduckgo.com"_q);
			auto read = apart<Found>(run, [answer, second] {
				const auto html = decoded(answer.bytes, answer.type);
				// A site that wants to know whether a person asks gave no answer. That is never got around.
				const auto doubts = std::ranges::any_of(QStringList{ u"anomaly-modal"_q, u"captcha"_q, u"turnstile"_q },
					[&](const QString &sign) { return html.contains(sign, Qt::CaseInsensitive); });
				return Found{ second ? secondHits(html) : firstHits(html), !html.isEmpty() && !doubts };
			}, kPatience);
			found = co_await read;
		} catch (const Refusal &) {
		}
		if (!found.first.isEmpty()) {
			_second = second;
			co_return found.first;
		}
		if (found.second) answered = true;
	}
	if (!answered) throw Refusal{ u"The web search can’t be reached."_q };
	co_return QList<WebLink>();
}

}
