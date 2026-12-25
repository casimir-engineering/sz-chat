#include "ChatAgent.h"

#include "ChatCallEngine.h"

#include <QtCore/QSettings>

// The settings the Assistant can change, by their names in assistant-tools.json.
using namespace ChatUi;
using namespace ChatAgent;

namespace {

const auto kThemes = QStringList{ u"system"_q, u"day"_q, u"night"_q, u"sunset"_q };

struct Relay {
	QString name, key;
	bool number = false;
};
const auto kRelay = QList<Relay>{
	{ u"relay_messages"_q, u"friends"_q },
	{ u"relay_bitchat"_q, u"bitchat"_q },
	{ u"relay_hops"_q, u"hops"_q, true },
	{ u"relay_picture_limit"_q, u"picture_kib"_q, true },
	{ u"relay_hourly_limit"_q, u"budget_kib_hour"_q, true },
};

QString word(bool on) {
	return on ? u"on"_q : u"off"_q;
}

}

QMap<QString, QString> ChatWindow::State::Agent::settingsNow() const {
	const auto prefs = QSettings();
	auto result = QMap<QString, QString>{
		{ u"theme"_q, kThemes.value(prefs.value(u"appearance"_q, 0).toInt(), kThemes.first()) },
		{ u"screen_text_priority"_q, word(prefs.value(u"calls/textPriority"_q, true).toBool()) },
	};
	if (s->supportsFocus) {
		result.insert(u"notifications"_q, word(s->notifications.enabled));
		result.insert(u"notification_names"_q, word(s->notifications.names));
		result.insert(u"notification_text"_q, word(s->notifications.preview));
		result.insert(u"message_sounds"_q, word(s->notifications.sound));
		result.insert(u"call_sound"_q, word(s->notifications.calls));
		result.insert(u"unread_count"_q, word(s->notifications.badge));
	}
	if (s->translation.supported && !s->translation.state.isEmpty()) result.insert(u"translation_language"_q, s->readingLanguage());
	if (s->feedback.supported) result.insert(u"feedback_button"_q, word(prefs.value(u"feedback/button"_q, true).toBool()));
	for (const auto &one : kRelay) {
		const auto value = s->meshOptions[one.key];
		if (!value.isUndefined()) result.insert(one.name, one.number ? QString::number(value.toInt()) : word(value.toBool()));
	}
	return result;
}

ChatAgent::Task<> ChatWindow::State::Agent::applySetting(Run run, QString name, QString value) {
	const auto on = value == u"on";
	const auto keep = [&](bool &field, const QString &key) {
		field = on;
		QSettings().setValue(key, on);
		s->updateBadge();
	};
	if (name == u"theme") {
		QSettings().setValue(u"appearance"_q, int(kThemes.indexOf(value)));
		s->theme();
	} else if (name == u"notifications" || name == u"notification_text") {
		const auto enabled = name == u"notifications";
		(void)co_await call(run, u"set_notifications"_q, { { enabled ? u"enabled"_q : u"preview"_q, on } });
		(enabled ? s->notifications.enabled : s->notifications.preview) = on;
		if (!on) s->clearAlerts();
	} else if (name == u"notification_names") {
		keep(s->notifications.names, u"alerts/names"_q);
		if (!on) s->clearAlerts();
	} else if (name == u"message_sounds") {
		keep(s->notifications.sound, u"alerts/sound"_q);
	} else if (name == u"call_sound") {
		keep(s->notifications.calls, u"alerts/calls"_q);
	} else if (name == u"unread_count") {
		keep(s->notifications.badge, u"alerts/badge"_q);
	} else if (name == u"screen_text_priority") {
		s->engine->setTextPriority(on);
	} else if (name == u"translation_language") {
		const auto state = co_await call(run, u"translate_set"_q, { { u"to"_q, value } });
		s->translation.state = state;
		s->translation.original.clear();
		s->translation.seen.clear();
		s->refreshThread();
		s->watchVisible();
	} else if (name == u"feedback_button") {
		QSettings().setValue(u"feedback/button"_q, on);
		s->showFeedbackButtons();
	} else {
		for (const auto &one : kRelay) {
			if (one.name != name) continue;
			const auto data = co_await call(run, u"set_mesh"_q, { { one.key, one.number ? QJsonValue(value.toInt()) : QJsonValue(on) } });
			s->applyMesh(data);
			co_return;
		}
		throw Refusal{ u"There is no setting %1."_q.arg(name) };
	}
}

ChatAgent::Task<Outcome> ChatWindow::State::Agent::changeSetting(Run run, QString name, QString raw) {
	const auto now = settingsNow();
	const auto wanted = name.toLower().replace(u' ', u'_');
	const Setting *setting = nullptr;
	for (const auto &one : ToolBox::get().settings) if (one.name == wanted && now.contains(wanted)) setting = &one;
	if (!setting) throw Refusal{ u"There is no setting %1. There are: %2."_q.arg(name, QStringList(now.keys()).join(u", "_q)) };
	const auto read = setting->field.read(raw);
	auto value = setting->field.type == u"on" ? word(read.toBool()) : read.toString();
	if (wanted == u"translation_language") {
		const auto low = value.toLower();
		if (low == u"zh" || low == u"zh-cn") value = u"zh-Hans"_q;
		if (low == u"zh-tw" || low == u"zh-hk") value = u"zh-Hant"_q;
		auto known = QStringList();
		for (const auto one : s->translation.state[u"languages"].toArray()) known.append(one.toString());
		const auto at = known.indexOf(value, 0, Qt::CaseInsensitive);
		if (at < 0) throw Refusal{ u"There are only: %1."_q.arg(known.join(u", "_q)) };
		value = known.at(at);
	}
	const auto before = now.value(wanted);
	if (before == value) co_return Outcome{ { { u"done"_q, true }, { u"note"_q, u"It was set to this already."_q } }, {}, nullptr, nullptr };
	co_await applySetting(run, wanted, value);
	// As the app itself calls them.
	const auto shown = [&](const QString &text) {
		if (wanted == u"translation_language") return fullLanguage(text);
		if (wanted == u"theme") return QStringList{ tr("System"), tr("Light"), tr("Dark"), tr("Sunset") }.value(int(kThemes.indexOf(text)));
		return text == u"on" ? tr("on") : text == u"off" ? tr("off") : text;
	};
	const auto line = tr("%1: %2, was %3").arg(setting->label, shown(value), shown(before));
	co_return Outcome{ { { u"done"_q, true } }, line, [=, this](Run again) { return applySetting(again, wanted, before); }, nullptr };
}
