#pragma once

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QStringList>
#include <QtGui/QColor>

namespace ChatUi {

struct RouteIcon {
	QString method;
	bool moving = false;
	bool vpn = false;
	bool offline = false;
	bool found = false;
};

struct RouteStatus {
	QList<RouteIcon> icons;
	QString tooltip;
	QString accessible;
};

inline QColor routeColor(const RouteIcon &icon, QColor idle, QColor offline) {
	if (icon.offline) return offline;
	if (!icon.moving || icon.found) return idle;
	// Friends transfer palette, shared by the Mac and GTK clients.
	if (icon.method == u"lan") return QColor(0x22a35a);
	if (icon.method == u"p2p_wifi") return QColor(0x0ea5b0);
	if (icon.method == u"internet") return QColor(0x8b5cf6);
	if (icon.method == u"bluetooth") return QColor(0xf59e0b);
	if (icon.method == u"relay") return QColor(0x3983f7);
	return idle;
}

inline RouteStatus routeStatus(const QJsonObject &route, const QJsonObject &found = {}) {
	RouteStatus result;
	const auto kind = route.value("kind").toString();
	const auto live = kind == u"local" || kind == u"online";
	const auto nearby = [](const QString &method) {
		return method == u"lan" || method == u"p2p_wifi" || method == u"bluetooth";
	};
	const auto known = [&](const QString &method) {
		return nearby(method) || method == u"internet" || method == u"relay";
	};
	const auto add = [&](RouteIcon icon) {
		for (auto &prior : result.icons) {
			if (prior.method != icon.method) continue;
			prior.moving |= icon.moving;
			return;
		}
		result.icons.push_back(icon);
	};

	const auto label = route.value("label").toString().trimmed();
	if (live && !label.isEmpty()) {
		// A reported idle lane must override stale legacy movement data.
		const auto lanes = route.value("live_routes").toArray();
		const auto moving = route.value("moving").toArray();
		for (const auto lane : lanes) {
			const auto method = lane[u"method"].toString();
			if (known(method)) add({ method, lane[u"state"] == "carrying" });
		}
		if (lanes.isEmpty()) {
			for (const auto entry : route.value("carried").toArray()) {
				const auto method = entry.toString();
				if (known(method)) add({ method, moving.contains(method) });
			}
		}
		if (result.icons.isEmpty()) {
			auto method = route.value("method").toString();
			if (!known(method)) method = kind == u"local" ? QStringLiteral("lan") : QStringLiteral("internet");
			add({ method, lanes.isEmpty() && moving.contains(method) });
		}
		const auto vpn = route.value("vpn").toObject();
		auto shield = vpn.value("ours").toBool() || vpn.value("theirs").toBool();
		auto carrying = false;
		for (auto &icon : result.icons) {
			carrying |= icon.moving;
			if (shield && (icon.method == u"internet" || icon.method == u"relay")) {
				icon.vpn = true;
				shield = false;
			}
		}
		const auto activity = route.value("moving_label").toString().trimmed();
		result.tooltip = result.accessible = label;
		if (carrying && !activity.isEmpty() && activity != label) {
			result.tooltip = activity;
			result.accessible += QStringLiteral(" · ") + activity;
		}
	}
	const auto connected = result.icons.size();
	const auto seen = found.value("label").toString().trimmed();
	if (!seen.isEmpty()) {
		for (const auto value : found.value("methods").toArray()) {
			if (nearby(value.toString())) add({ value.toString(), false, false, false, true });
		}
	}
	if (result.icons.size() > connected) {
		const auto suffix = (connected ? QStringLiteral(" · ") : QString()) + seen;
		result.tooltip += suffix;
		result.accessible += suffix;
	}
	if (result.icons.isEmpty() && !label.isEmpty() && (kind == u"offline" || kind == u"connecting")) {
		add({ kind == u"offline" ? kind : QStringLiteral("internet"), false, false, true });
		result.tooltip = result.accessible = label;
	}
	return result;
}

} // namespace ChatUi
