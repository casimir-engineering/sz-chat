#include "ChatWindowState.h"

#include <QtWidgets/QFormLayout>

using namespace ChatUi;

namespace {

QString nodeText(const QJsonArray &nodes) {
	auto lines = QStringList();
	for (const auto node : nodes) {
		auto fields = QStringList();
		for (const auto key : { "name", "address", "info" }) {
			const auto text = str(node.toObject(), key).simplified();
			if (!text.isEmpty()) fields.append(text);
		}
		if (!fields.isEmpty()) lines.append(fields.join(u'\n'));
	}
	return lines.join(u"\n\n"_q);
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
		const auto prior = str(data, "prior_route");
		const auto text = (prior.isEmpty() ? QString() : routeLabel(prior) + u" → "_q)
		    + routeLabel(str(data, "route"));
		const auto route = label(text, u"name"_q);
		route->setWordWrap(true);
		route->setObjectName(u"messageRoute"_q);
		fields->addRow(label(tr("Route")), route);
		const auto hops = data[u"hops"].toInt(-1);
		const auto count = label(hops < 0 ? tr("Unknown") : QString::number(hops), u"name"_q);
		count->setObjectName(u"messageHops"_q);
		fields->addRow(label(tr("Hops")), count);
		box->addLayout(fields);
		if (debug && flag(meshOptions, "debug")) {
			const auto text = nodeText(data[u"nodes"].toArray());
			if (!text.isEmpty()) {
				box->addWidget(label(tr("Nodes"), u"section"_q));
				const auto nodes = new QPlainTextEdit();
				nodes->setObjectName(u"messageNodes"_q);
				nodes->setReadOnly(true);
				nodes->setPlainText(text);
				nodes->setMinimumHeight(st::composerHeight);
				box->addWidget(nodes);
				if (data.contains(u"next_offset"_q)) {
					const auto row = new QHBoxLayout();
					const auto prev = button(tr("Previous"), u"previousNodes"_q);
					const auto next = button(tr("More nodes"), u"moreNodes"_q);
					prev->setEnabled(false);
					next->setProperty("offset", data[u"next_offset"].toInt());
					row->addWidget(prev);
					row->addStretch();
					row->addWidget(next);
					box->addLayout(row);
					const auto guard = QPointer<QDialog>(popup);
					const auto load = [=, this](int offset) {
						if (!guard || !flag(meshOptions, "debug") || chatToken != active) return;
						auto request = query;
						request.insert(u"offset"_q, offset);
						const auto back = prev->isEnabled();
						const auto more = next->isEnabled();
						prev->setEnabled(false);
						next->setEnabled(false);
						send(u"message_info"_q, request, [=, this](bool ok, QJsonObject page) {
							if (!guard || chatToken != active || !flag(meshOptions, "debug")) return;
							if (!ok) {
								prev->setEnabled(back);
								next->setEnabled(more);
								return;
							}
							nodes->setPlainText(nodeText(page[u"nodes"].toArray()));
							prev->setEnabled(offset > 0);
							prev->setProperty("offset", std::max(0, offset - 32));
							next->setEnabled(page.contains(u"next_offset"_q));
							next->setProperty("offset", page[u"next_offset"].toInt());
						});
					};
					for (const auto control : {prev, next}) {
						connect(control, &QPushButton::clicked, popup, [=] { load(control->property("offset").toInt()); });
					}
				}
			}
		}
		const auto done = button(tr("Done"), u"closeInfo"_q);
		connect(done, &QPushButton::clicked, popup, &QDialog::accept);
		box->addWidget(done, 0, Qt::AlignRight);
		popup->show();
	});
}
