#include "ChatWindowState.h"

#include <QtCore/QSettings>
#include <QtWidgets/QCheckBox>

using namespace ChatUi;

void ChatWindow::State::applyNotifications(const QJsonObject &settings) {
	notificationsButton->setVisible(!settings.isEmpty());
	if (settings.isEmpty()) return;
	const auto enabled = obj(settings, "enabled")[u"value"].toBool(true);
	const auto preview = obj(settings, "preview")[u"value"].toBool(true);
	if ((!enabled && notifications.enabled) || (!preview && notifications.preview)) clearAlerts();
	notifications.enabled = enabled;
	notifications.preview = preview;
}

void ChatWindow::State::updateBadge() {
	auto count = 0;
	if (notifications.badge) {
		for (const auto row : inbox[u"rows"].toArray()) {
			if (row[u"unread"].toBool() && !row[u"blocked"].toBool() && !muted(row[u"conversation_id"].toString())) ++count;
		}
		for (const auto row : plugin.rows) {
			if (row[u"unread"].toBool() && !row[u"muted"].toBool()) ++count;
		}
		for (const auto row : groupList[u"groups"].toArray()) {
			if ((row[u"unread"].toBool() || row[u"unread_count"].toInt() > 0)
				&& !muted(u"group:"_q + row[u"group_id"].toString())) ++count;
		}
	}
	if (std::exchange(badgeCount, count) != count) Q_EMIT w->unreadBadge(count);
}

void ChatWindow::State::notificationSettings() {
	if (!online || dialog || (!currentCall.isEmpty() && !compact)) return;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"alertsDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Notifications and sounds"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setMinimumWidth(st::sideWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	const auto enabled = settingCheck(box, u"allowAlerts"_q, tr("Message notifications"), notifications.enabled);
	const auto names = settingCheck(box, u"alertNames"_q, tr("Show names and photos"), notifications.names);
	const auto preview = settingCheck(box, u"alertPreview"_q, tr("Show message previews"), notifications.preview);
	const auto sound = settingCheck(box, u"alertSound"_q, tr("Message sounds"), notifications.sound);
	const auto calls = settingCheck(box, u"callSound"_q, tr("Incoming call sound"), notifications.calls);
	const auto badge = settingCheck(box, u"alertBadge"_q, tr("Show unread chat count"), notifications.badge);
	const auto example = panel(u"card"_q);
	const auto card = new QVBoxLayout(example);
	const auto title = label({}, u"name"_q);
	const auto body = label({}, u"meta"_q);
	card->addWidget(title);
	card->addWidget(body);
	box->addWidget(example);
	const auto update = [=] {
		sound->setEnabled(enabled->isChecked());
		preview->setEnabled(enabled->isChecked() && names->isChecked());
		example->setVisible(enabled->isChecked());
		title->setText(names->isChecked() ? tr("Alex") : tr("SZ Chat"));
		body->setText(names->isChecked() && preview->isChecked() ? tr("See you soon") : tr("New message"));
	};
	for (const auto check : { enabled, names, preview }) connect(check, &QCheckBox::toggled, popup, update);
	update();
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelAlerts"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	actions->addWidget(cancel);
	const auto save = button(tr("Save"), u"saveAlerts"_q, u"primary"_q);
	save->setDefault(true);
	actions->addWidget(save);
	box->addLayout(actions);
	connect(save, &QPushButton::clicked, popup, [=, this] {
		if (!online || dialog != popup) return;
		const auto next = NotificationOptions{ enabled->isChecked(), preview->isChecked(),
			names->isChecked(), sound->isChecked(), calls->isChecked(), badge->isChecked() };
		popup->setEnabled(false);
		const auto guard = QPointer<QDialog>(popup);
		send(u"set_notifications"_q, {
			{ u"enabled"_q, next.enabled },
			{ u"preview"_q, next.preview && next.names },
		}, [guard, next, this](bool ok, QJsonObject) {
			if (guard) guard->setEnabled(true);
			if (!ok) return;
			if (!next.enabled || !next.names || !next.preview) clearAlerts();
			notifications = next;
			auto prefs = QSettings();
			prefs.setValue(u"alerts/names"_q, next.names);
			prefs.setValue(u"alerts/sound"_q, next.sound);
			prefs.setValue(u"alerts/calls"_q, next.calls);
			prefs.setValue(u"alerts/badge"_q, next.badge);
			updateBadge();
			if (guard) guard->accept();
		});
	});
	popup->show();
}
