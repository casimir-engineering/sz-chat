#include "ChatPictureModels.h"

#include "ChatPreview.h"
#include "ChatStyle.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QSettings>
#include <QtCore/QTimer>
#include <QtNetwork/QNetworkReply>
#ifdef SZCHAT_LOCAL_ONLY
#include <QtCore/QCoreApplication>
#endif

#include <algorithm>
#include <memory>
#include <optional>

namespace ChatUi {

QString dollars(double value) {
	if (value < .001) return QObject::tr("less than $0.001");
	auto text = QString::number(value, 'f', 3);
	if (text.endsWith(u'0')) text.chop(1);
	return u"$"_q + text;
}

namespace {

constexpr auto kBase = "https://openrouter.ai/api/v1";
// Priced for each picture and among the cheapest.
constexpr auto kFirst = "krea/krea-2-medium-turbo";
constexpr auto kSetting = "pictureModel";
constexpr auto kLargestList = 16 * 1024 * 1024;
constexpr auto kLargestPicture = 24 * 1024 * 1024;
constexpr auto kAtOnce = 4;

std::optional<QStringList> values(const QJsonObject &can, const char *key) {
	const QJsonValue listed = obj(can, key)[u"values"_q];
	if (!listed.isArray()) return {};
	auto result = QStringList();
	for (const auto value : listed.toArray()) result.append(value.toString());
	return result;
}

// Only what makes a square picture out of words alone, in a format we can read.
bool usable(const QJsonObject &entry) {
	const auto can = obj(entry, "supported_parameters");
	const auto shapes = values(can, "aspect_ratio");
	const auto formats = values(can, "output_format");
	return !str(entry, "id").endsWith(u":batch"_q)
		&& obj(entry, "architecture")[u"output_modalities"_q].toArray().contains(u"image"_q)
		&& obj(can, "input_references")[u"min"_q].toInt() == 0
		&& (!shapes || shapes->contains(u"1:1"_q))
		&& (!formats || formats->contains(u"png"_q) || formats->contains(u"jpeg"_q) || formats->contains(u"webp"_q));
}

// What one picture costs, if there is a price for that. With several companies, the highest.
QString perPicture(const QJsonObject &answer, const QString &size) {
	auto most = 0.;
	for (const auto company : answer[u"endpoints"].toArray()) {
		auto exact = 0., plain = 0.;
		for (const auto value : company[u"pricing"].toArray()) {
			const auto line = value.toObject();
			if (str(line, "billable") != u"output_image"_q) continue;
			if (str(line, "unit") != u"image"_q) return {};
			const auto variant = str(line, "variant");
			const auto amount = line[u"cost_usd"_q].toVariant().toString().toDouble();
			if (variant.isEmpty()) plain = plain ? plain : amount;
			else if (!exact && !variant.compare(size, Qt::CaseInsensitive)) exact = amount;
		}
		const auto amount = exact ? exact : plain;
		if (amount <= 0.) return {};
		most = std::max(most, amount);
	}
	return most > 0. ? QObject::tr("%1 per picture").arg(dollars(most)) : QString();
}

MadePicture failed(const QString &why, bool key = false) {
	return { .problem = why, .key = key };
}

MadePicture read(int status, const QByteArray &bytes) {
	switch (status) {
	case 200: break;
	case 401: return failed(QObject::tr("OpenRouter doesn’t accept your key."), true);
	case 402: return failed(QObject::tr("Your OpenRouter credit is used up."));
	case 400: case 403: case 422:
		return failed(QObject::tr("This model refused. Change the description or choose another model."));
	case 404: return failed(QObject::tr("This model isn’t available now. Choose another one."));
	case 429: return failed(QObject::tr("Too many requests. Try again later."));
	default: return failed(QObject::tr("The model didn’t answer. Try again or choose another one."));
	}
	const auto answer = QJsonDocument::fromJson(bytes).object();
	const auto data = str(answer[u"data"].toArray().at(0).toObject(), "b64_json");
	if (data.isEmpty()) return failed(QObject::tr("The model sent no picture. Change the description or choose another model."));
	auto result = MadePicture{ .image = ChatPreview::received(QByteArray::fromBase64(data.toLatin1())) };
	if (result.image.isNull()) return failed(QObject::tr("The picture can’t be shown. Choose another model."));
	const auto cost = obj(answer, "usage")[u"cost"_q].toVariant().toString().toDouble();
	if (cost > 0.) result.cost = dollars(cost);
	return result;
}

}

void PictureModels::ask(const QString &path, std::function<void(QJsonObject)> done) {
#ifdef SZCHAT_LOCAL_ONLY
	// Trial copies ask nobody.
	const auto answer = qApp->property("pictureTestLists").toJsonObject()[path].toObject();
	QTimer::singleShot(50, this, [=] { done(answer); });
#else
	if (!_network) _network = new QNetworkAccessManager(this);
	const auto reply = _network->get(plainRequest(QString::fromLatin1(kBase) + path));
	connect(reply, &QNetworkReply::readyRead, reply, [reply] {
		if (reply->bytesAvailable() > kLargestList) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=] {
		reply->deleteLater();
		const auto fine = reply->error() == QNetworkReply::NoError
			&& reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() == 200;
		done(fine ? QJsonDocument::fromJson(reply->readAll()).object() : QJsonObject());
	});
#endif
}

void PictureModels::load() {
	if (_loading || !_list.isEmpty()) return;
	_loading = true;
	emit changed();
	const auto end = [this] {
		_loading = false;
		emit changed();
		for (auto i = 0; i != kAtOnce; ++i) price();
	};
	// Only the first list knows who keeps nothing, and only the second one what a model can do.
	ask(u"/models?output_modalities=image&zdr=true"_q, [=, this](QJsonObject kept) {
		auto known = QSet<QString>();
		for (const auto value : kept[u"data"].toArray()) known.insert(value[u"id"].toString());
		if (known.isEmpty()) return end();
		ask(u"/images/models"_q, [=, this](QJsonObject all) {
			auto entries = QJsonArray();
			for (const auto value : all[u"data"].toArray()) {
				const auto entry = value.toObject();
				if (!known.contains(str(entry, "id")) || !usable(entry)) continue;
				entries.append(entry);
				_abilities.insert(str(entry, "id"), obj(entry, "supported_parameters"));
			}
			_list = readModels(entries, [](const QJsonObject &) { return QString(); });
			for (const auto &model : std::as_const(_list)) _unpriced.append(model.id);
			end();
		});
	});
}

// Each model has its own list of prices. The models are shown before those are here.
void PictureModels::price() {
	if (_unpriced.isEmpty() || _asking == kAtOnce) return;
	const auto id = _unpriced.takeFirst();
	++_asking;
	ask(u"/images/models/%1/endpoints"_q.arg(id), [=, this](QJsonObject answer) {
		--_asking;
		if (answer.contains(u"data"_q)) answer = obj(answer, "data");
		const auto cost = perPicture(answer, size(id));
		for (auto &model : _list) {
			if (model.id == id) model.cost = cost;
		}
		if (!cost.isEmpty()) emit changed();
		price();
	});
}

QString PictureModels::chosen() const {
	const auto before = QSettings().value(QString::fromLatin1(kSetting)).toString();
	const auto first = QString::fromLatin1(kFirst);
	const auto there = [this](const QString &id) {
		return std::any_of(_list.begin(), _list.end(), [&](const Model &model) { return model.id == id; });
	};
	if (modelName(before) && (_list.isEmpty() || there(before))) return before;
	return _list.isEmpty() || there(first) ? first : _list.first().id;
}

void PictureModels::choose(const QString &id) {
	QSettings().setValue(QString::fromLatin1(kSetting), id);
}

// The smallest there is. The picture is shown small.
QString PictureModels::size(const QString &model) const {
	const auto listed = values(_abilities.value(model), "resolution");
	for (const auto &size : { u"512"_q, u"768"_q, u"1K"_q, u"1.5K"_q, u"2K"_q, u"2.5K"_q, u"3.5K"_q, u"4K"_q, u"8K"_q }) {
		if (listed && listed->contains(size)) return size;
	}
	return {};
}

QJsonObject PictureModels::request(const QString &model, const QString &words) const {
	auto result = QJsonObject{
		{ u"model"_q, model },
		{ u"prompt"_q, u"A picture for a small round icon: one clear subject in the middle, a plain background, no text. The subject: "_q + words },
		{ u"provider"_q, QJsonObject{ { u"data_collection"_q, u"deny"_q }, { u"zdr"_q, true } } },
	};
	if (_abilities.value(model).contains(u"aspect_ratio"_q)) result.insert(u"aspect_ratio"_q, u"1:1"_q);
	if (const auto smallest = size(model); !smallest.isEmpty()) result.insert(u"resolution"_q, smallest);
	return result;
}

QPointer<QObject> PictureModels::make(const QString &key, const QString &model, const QString &words, std::function<void(MadePicture)> done) {
	const auto job = new QObject(this);
	const auto give = [=, guard = QPointer<QObject>(job)](const MadePicture &made) {
		if (!guard) return;
		guard->deleteLater();
		done(made);
	};
	if (words.contains(u"sk-or-v1-"_q) || words.contains(key)) {
		QTimer::singleShot(0, job, [=] { give(failed(tr("Take your key out of the description."))); });
		return job;
	}
	const auto body = QJsonDocument(request(model, words)).toJson(QJsonDocument::Compact);
#ifdef SZCHAT_LOCAL_ONLY
	qApp->setProperty("pictureTestBody", body);
	QTimer::singleShot(qApp->property("pictureTestWait").toInt(), job, [=] {
		give(read(qApp->property("pictureTestStatus").toInt(), qApp->property("pictureTestAnswer").toByteArray()));
	});
#else
	if (!_network) _network = new QNetworkAccessManager(this);
	auto http = plainRequest(QString::fromLatin1(kBase) + u"/images"_q);
	http.setTransferTimeout(240000);
	http.setHeader(QNetworkRequest::ContentTypeHeader, u"application/json"_q);
	http.setRawHeader("Authorization", QByteArray("Bearer ") + key.toUtf8());
	const auto reply = _network->post(http, body);
	enum class End { None, Silent, Large };
	const auto sent = std::make_shared<bool>(false);
	const auto end = std::make_shared<End>(End::None);
	connect(job, &QObject::destroyed, reply, &QNetworkReply::abort);
	connect(reply, &QNetworkReply::requestSent, reply, [=] { *sent = true; });
	QTimer::singleShot(15000, reply, [=] {
		if (!*sent) reply->abort();
	});
	QTimer::singleShot(240000, reply, [=] {
		*end = End::Silent;
		reply->abort();
	});
	connect(reply, &QNetworkReply::readyRead, reply, [=] {
		if (reply->bytesAvailable() <= kLargestPicture) return;
		*end = End::Large;
		reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=] {
		reply->deleteLater();
		const auto status = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		if (*end == End::Large) return give(failed(tr("The picture is too large. Choose another model.")));
		if (*end == End::Silent || (*sent && reply->error() == QNetworkReply::OperationCanceledError)) return give(read(0, {}));
		// A refusal is an answer too. An answer that broke off is none.
		if (!status || (status == 200 && reply->error() != QNetworkReply::NoError)) {
			return give(failed(tr("Couldn’t reach OpenRouter. Check your internet connection.")));
		}
		give(read(status, reply->readAll()));
	});
#endif
	return job;
}

}
