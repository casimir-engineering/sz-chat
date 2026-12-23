#include "ChatWindowState.h"

#include <QtWidgets/QFormLayout>

using namespace ChatUi;

namespace {

bool validHops(const QString &route, int count) {
	if (route == u"lan" || route == u"p2p_wifi" || route == u"internet") return count == 1;
	if (route == u"mailbox") return count == 2;
	if (route == u"relay") return count == 2 || count == 3;
	return (route == u"bluetooth" || route == u"mixed") && count >= 1 && count <= 7;
}

QString routeLabel(const QString &route) {
	if (route == u"bluetooth") return QObject::tr("Bluetooth");
	if (route == u"p2p_wifi") return QObject::tr("Wi-Fi Direct");
	if (route == u"lan") return QObject::tr("Local network");
	if (route == u"internet") return QObject::tr("Internet");
	if (route == u"relay") return QObject::tr("Relay");
	if (route == u"mailbox") return QObject::tr("Offline relay");
	if (route == u"mixed") return QObject::tr("Multiple routes");
	return QObject::tr("Unknown");
}

}

void ChatWindow::State::messageInfo(const QJsonObject &item) {
	const auto message = str(item, grouped ? "history_id" : "item_id");
	if (dialog || !online || !supportsMesh || message.isEmpty()) return;
	const auto active = chatToken;
	const auto debug = flag(meshOptions, "debug");
	const auto query = QJsonObject{
		{ grouped ? u"group_id"_q : u"conversation_id"_q, id },
		{ u"message_id"_q, message },
	};
	send(u"message_info"_q, query, [=, this](bool ok, QJsonObject data) {
		if (!ok || chatToken != active || dialog || (!currentCall.isEmpty() && !compact)) return;
		const auto popup = new QDialog(w);
		dialog = popup;
		popup->setObjectName(u"messageInfo"_q);
		popup->setAttribute(Qt::WA_DeleteOnClose);
		popup->setWindowTitle(tr("Message info"));
		popup->setWindowModality(Qt::WindowModal);
		popup->setMinimumWidth(st::sideWidth);
		popup->setMaximumWidth(st::columnWidth);
		const auto box = new QVBoxLayout(popup);
		box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
		box->setSpacing(st::inset);
		const auto fields = new QFormLayout();
		fields->setSpacing(st::inset);
		const auto transport = str(data, "route");
		const auto route = label(routeLabel(transport), u"name"_q);
		route->setWordWrap(true);
		route->setObjectName(u"messageRoute"_q);
		const auto forwarded = data.contains(u"prior_route"_q) || data[u"forwarded"].toBool();
		const auto title = label(forwarded ? tr("Final link") : tr("Route"));
		title->setObjectName(u"messageRouteTitle"_q);
		fields->addRow(title, route);
		const auto rawHops = data[u"hops"].toInt(-1);
		const auto hops = !forwarded && validHops(transport, rawHops) ? rawHops : -1;
		const auto count = label(hops < 0 ? tr("Unknown") : QString::number(hops), u"name"_q);
		count->setObjectName(u"messageHops"_q);
		fields->addRow(label(tr("Hops")), count);
		box->addLayout(fields);
		if (debug && flag(meshOptions, "debug")) {
			const auto note = label(tr("Node identities and addresses aren’t saved or shared by diagnostics."), u"meta"_q, true);
			note->setObjectName(u"messageInfoPrivacy"_q);
			box->addWidget(note);
		}
		const auto done = button(tr("Done"), u"closeInfo"_q);
		connect(done, &QPushButton::clicked, popup, &QDialog::accept);
		box->addWidget(done, 0, Qt::AlignRight);
		popup->show();
	});
}
