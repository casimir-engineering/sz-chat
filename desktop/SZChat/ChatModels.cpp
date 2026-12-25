#include "ChatModels.h"
#include "ChatPictureModels.h"
#include "ChatWindowState.h"

#include <QtCore/QJsonDocument>
#include <QtCore/QRegularExpression>
#include <QtGui/QPainter>
#include <QtNetwork/QNetworkReply>
#include <QtWidgets/QStyledItemDelegate>

#include <algorithm>
#include <cmath>

using namespace ChatUi;

namespace {

constexpr auto kDetail = Qt::UserRole + 1;
constexpr auto kNow = Qt::UserRole + 2;
constexpr auto kLargest = 16 * 1024 * 1024;

// What our own request asks for (assistant.rs). Without it the list would offer models that refuse it.
constexpr auto kModels = "https://openrouter.ai/api/v1/models?output_modalities=text"
	"&supported_parameters=structured_outputs&endpoints=/api/v1/chat/completions&zdr=true";

// Dollars for a million tokens. Empty if it isn’t known.
QString price(const QJsonValue &value) {
	auto ok = false;
	const auto amount = value.toString().toDouble(&ok) * 1000000.;
	if (!ok || amount < 0.) return {};
	auto digits = 2;
	if (amount > 0. && amount < .01) {
		while (digits < 8 && qRound64(amount * std::pow(10., digits)) < 1) ++digits;
	}
	auto text = QString::number(amount, 'f', digits);
	if (text.endsWith(u".00"_q)) text.chop(3);
	return u"$"_q + text;
}

QString cost(const QJsonObject &entry) {
	const auto costs = obj(entry, "pricing");
	const auto in = price(costs[u"prompt"_q]), out = price(costs[u"completion"_q]);
	return in == u"$0"_q && out == u"$0"_q ? QObject::tr("Free")
		: in.isEmpty() || out.isEmpty() ? QString() : QObject::tr("%1 to read, %2 to write").arg(in, out);
}

QList<Model> read(const QJsonArray &data) {
	auto writing = QJsonArray();
	for (const auto &value : data) {
		if (obj(value.toObject(), "architecture")[u"output_modalities"_q].toArray() == QJsonArray{ u"text"_q }) writing.append(value);
	}
	return readModels(writing, cost);
}

class Rows final : public QStyledItemDelegate {
public:
	Rows(QObject *parent, Colors colors) : QStyledItemDelegate(parent), _colors(colors) {}

private:
	QSize sizeHint(const QStyleOptionViewItem &, const QModelIndex &index) const override {
		const auto lines = QFontMetrics(font(st::text)).height()
			+ (index.data(kDetail).toString().isEmpty() ? 0 : QFontMetrics(font(st::small)).height());
		return { 1, lines + 2 * st::unit };
	}
	void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override {
		p->save();
		if (option.state & (QStyle::State_Selected | QStyle::State_MouseOver)) p->fillRect(option.rect, _colors.hover);
		auto area = option.rect.adjusted(st::gap, st::unit, -st::gap, -st::unit);
		if (index.data(kNow).toBool()) {
			const auto side = st::icon;
			TelegramUi::icon(u"check"_q, _colors.ink).paint(p, QRect(area.right() - side,
				area.center().y() - side / 2, side, side));
			area.setRight(area.right() - side - st::gap);
		}
		const auto line = [&](const QString &text, const QFont &face, const QColor &color) {
			const auto metrics = QFontMetrics(face);
			p->setFont(face);
			p->setPen(color);
			p->drawText(QRect(area.left(), area.top(), area.width(), metrics.height()), Qt::AlignLeft | Qt::AlignVCenter,
				metrics.elidedText(text, Qt::ElideRight, area.width()));
			area.setTop(area.top() + metrics.height());
		};
		line(index.data().toString(), font(st::text), _colors.text);
		line(index.data(kDetail).toString(), font(st::small), _colors.muted);
		p->restore();
	}

	Colors _colors;

};

}

bool ChatUi::modelName(const QString &text) {
	static const auto known = QRegularExpression(u"\\A[A-Za-z0-9_.:-]+(?:/[A-Za-z0-9_.:-]+)+\\z"_q);
	return text.size() <= 128 && known.match(text).hasMatch();
}

QString ChatUi::Model::detail() const {
	const auto when = created > 0 ? QLocale(QLocale::English).toString(QDateTime::fromSecsSinceEpoch(created).date(), u"MMM yyyy"_q) : QString();
	auto parts = QStringList{ maker, when, cost };
	parts.removeAll(QString());
	return parts.join(u" · "_q);
}

QList<Model> ChatUi::readModels(const QJsonArray &entries, const std::function<QString(const QJsonObject &)> &cost) {
	auto result = QList<Model>();
	auto makers = QHash<QString, QString>();
	for (const auto &value : entries) {
		const auto entry = value.toObject();
		auto model = Model{ .id = str(entry, "id"), .name = str(entry, "name").simplified(), .cost = cost(entry),
			.created = entry[u"created"].toInteger() };
		if (!modelName(model.id)) continue;
		const auto gap = model.name.indexOf(u": "_q);
		if (gap > 0) {
			model.maker = model.name.left(gap);
			model.name = model.name.mid(gap + 2);
			makers.insert(model.id.section(u'/', 0, 0), model.maker);
		}
		if (model.name.isEmpty()) model.name = model.id;
		result.append(model);
	}
	for (auto &model : result) {
		if (model.maker.isEmpty()) model.maker = makers.value(model.id.section(u'/', 0, 0));
	}
	std::sort(result.begin(), result.end(), [](const Model &a, const Model &b) {
		return a.created != b.created ? a.created > b.created : QString::localeAwareCompare(a.name, b.name) < 0;
	});
	return result;
}

QNetworkRequest ChatUi::plainRequest(const QString &address) {
	auto http = QNetworkRequest(QUrl(address));
	http.setTransferTimeout(60000);
	http.setHeader(QNetworkRequest::UserAgentHeader, u"SZ Chat"_q);
	http.setAttribute(QNetworkRequest::CookieLoadControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::CookieSaveControlAttribute, QNetworkRequest::Manual);
	http.setAttribute(QNetworkRequest::RedirectPolicyAttribute, QNetworkRequest::ManualRedirectPolicy);
	http.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
	http.setAttribute(QNetworkRequest::CacheSaveControlAttribute, false);
	return http;
}

// Without the key and with nothing about the person.
void ChatWindow::State::loadModels(std::function<void(bool)> done) {
	if (!assistantModels.isEmpty()) return done(true);
	const auto reply = assistantNetwork->get(plainRequest(QString::fromLatin1(kModels)));
	connect(reply, &QNetworkReply::readyRead, reply, [reply] {
		if (reply->bytesAvailable() > kLargest) reply->abort();
	});
	connect(reply, &QNetworkReply::finished, this, [=, this] {
		reply->deleteLater();
		const auto fine = reply->error() == QNetworkReply::NoError
			&& reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt() == 200;
		const auto data = fine ? QJsonDocument::fromJson(reply->readAll()).object()[u"data"_q].toArray() : QJsonArray();
		if (read(data).isEmpty()) return done(false);
		assistantModels = data;
		done(true);
	});
}

// The list is loaded only when someone opens it.
void ChatWindow::State::chooseModel(QWidget *over, const QString &now, std::function<void(QString)> done, PictureModels *pictures) {
	const auto popup = new QDialog(over);
	popup->setObjectName(u"modelDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Choose a model"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto state = label(tr("Loading…"), u"meta"_q, true);
	state->setObjectName(u"modelState"_q);
	box->addWidget(state);
	const auto again = button(tr("Retry"), u"modelRetry"_q);
	again->hide();
	box->addWidget(again, 0, Qt::AlignLeft);
	const auto list = new QListWidget();
	list->setObjectName(u"modelList"_q);
	list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
	list->setMouseTracking(true);
	list->setItemDelegate(new Rows(list, palette));
	box->addWidget(list, 1);
	const auto search = ListSearch::above(list, box);
	const auto foot = new QHBoxLayout();
	foot->addStretch();
	foot->addWidget(control(u"cancelModel"_q, tr("Cancel"), [popup] { popup->reject(); }));
	box->addLayout(foot);
	const auto fill = [=, this] {
		state->setText(pictures ? tr("Where no price is shown, it depends on the picture. You see what each one cost.")
			: tr("Prices are for a million tokens, about 750,000 words. Long requests can cost more."));
		again->hide();
		const auto add = [=](const Model &model, bool current) {
			const auto item = new QListWidgetItem(model.name);
			item->setData(Qt::UserRole, model.id);
			item->setData(kNow, current);
			item->setData(kDetail, model.detail());
			setSearchWords(item, model.maker + u' ' + model.id);
			if (current) list->insertItem(0, item);
			else list->addItem(item);
		};
		auto found = now.isEmpty();
		for (const auto &model : pictures ? pictures->list() : read(assistantModels)) {
			add(model, model.id == now);
			found |= model.id == now;
		}
		if (!found) add(Model{ .id = now, .name = now }, true);
		search->refresh();
		if (search->isVisible()) search->setFocus();
	};
	const auto load = [=, this] {
		if (pictures) return pictures->load();
		if (!assistantModels.isEmpty()) return fill();
		again->hide();
		state->setText(tr("Loading…"));
		loadModels([=, guard = QPointer<QDialog>(popup)](bool ok) {
			if (!guard) return;
			if (ok) return fill();
			state->setText(tr("Couldn’t load the models. You can still type a name."));
			again->show();
		});
	};
	connect(again, &QPushButton::clicked, popup, load);
	const auto take = [=](QListWidgetItem *item) {
		const auto id = item->data(Qt::UserRole).toString();
		popup->accept();
		done(id);
	};
	connect(list, &QListWidget::itemClicked, popup, take);
	connect(list, &QListWidget::itemActivated, popup, take);
	if (pictures) connect(pictures, &PictureModels::changed, popup, [=] {
		if (pictures->list().isEmpty()) {
			state->setText(pictures->loading() ? tr("Loading…") : tr("Couldn’t load the models."));
			again->setVisible(!pictures->loading());
			return;
		}
		if (!list->count()) return fill();
		// Prices come one by one. Nothing moves for them.
		for (const auto &model : pictures->list()) {
			for (auto i = 0; i < list->count(); ++i) {
				if (list->item(i)->data(Qt::UserRole) == model.id) list->item(i)->setData(kDetail, model.detail());
			}
		}
	});
	popup->show();
	if (pictures && !pictures->list().isEmpty()) fill();
	load();
}
