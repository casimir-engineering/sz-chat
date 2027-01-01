#include "ChatBackground.h"
#include "ChatWindowState.h"

#include <QtCore/QSettings>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QFormLayout>
#include <QtWidgets/QSpinBox>

using namespace ChatUi;

void ChatWindow::State::applyMesh(const QJsonObject &settings) {
	meshOptions = settings;
	meshButton->setVisible(!settings.isEmpty());
	mesh.setEnabled(!relayPausedForCall && flag(settings, "bitchat"));
}

void ChatWindow::State::meshSettings() {
	if (dialog || (!currentCall.isEmpty() && !compact)) return;
	leaveSettings();
	const auto initial = meshOptions;
	const auto relayAvailable = online && !initial.isEmpty();
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"meshDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Settings"));
	popup->setWindowModality(Qt::WindowModal);
	popup->setMinimumWidth(st::sideWidth);
	const auto whole = new QVBoxLayout(popup);
	whole->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	whole->setSpacing(st::inset);
	const auto form = new QWidget();
	const auto box = new QVBoxLayout(form);
	box->setContentsMargins(0, 0, 0, 0);
	box->setSpacing(st::inset);
	searchSettings(popup, whole, form);
	const auto looks = new QComboBox();
	looks->setObjectName(u"appearance"_q);
	looks->setAccessibleName(tr("Appearance"));
	looks->addItems(appearances());
	looks->setCurrentIndex(QSettings().value(u"appearance"_q, 0).toInt());
	box->addWidget(label(tr("Appearance"), u"section"_q));
	box->addWidget(looks);
	const auto behind = new QHBoxLayout();
	behind->addWidget(label(tr("Chat background")));
	behind->addStretch();
	const auto background = button(ChatBackground::title(), u"chatBackground"_q);
	background->setAccessibleName(tr("Chat background: %1").arg(ChatBackground::title()));
	connect(background, &QPushButton::clicked, popup, [=, this] {
		ChatBackground::choose(popup, palette.dark, [=, this] {
			background->setText(ChatBackground::title());
			background->setAccessibleName(tr("Chat background: %1").arg(ChatBackground::title()));
			theme();
		});
	});
	behind->addWidget(background);
	box->addLayout(behind);
	const auto plugins = button(tr("Plugins"), u"pluginsSettings"_q);
	box->addWidget(plugins);
	connect(plugins, &QPushButton::clicked, popup, [=, this] { openMarketplace(popup); });
	const auto relay = panel(u"meshRelaySettings"_q);
	box->addWidget(relay);
	relay->setVisible(relayAvailable);
	const auto relayBox = new QVBoxLayout(relay);
	relayBox->setContentsMargins(0, 0, 0, 0);
	relayBox->setSpacing(st::inset);
	relayBox->addWidget(label(tr("Mesh relay"), u"section"_q));
	relayBox->addWidget(label(tr("Forward encrypted messages for nearby devices."), u"meta"_q, true));
	const auto friends = settingCheck(relayBox, u"friends"_q, tr("SZ Chat"), flag(initial, "friends"));
	const auto bitChat = settingCheck(relayBox, u"bitchat"_q, tr("BitChat over Bluetooth"), flag(initial, "bitchat"));
#if !defined(SZCHAT_MAC_MESH) && !defined(SZCHAT_LOCAL_ONLY)
	bitChat->hide();
#endif
	const auto limits = new QFormLayout();
	limits->setSpacing(st::gap);
	limits->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
	relayBox->addLayout(limits);
	const auto limit = [&](QString key, QString title, int low, int high) {
		const auto input = new QSpinBox();
		input->setAccessibleName(title);
		input->setObjectName(key);
		input->setRange(low, high);
		input->setValue(initial.value(key).toInt());
		input->setAlignment(Qt::AlignCenter);
		input->setButtonSymbols(QAbstractSpinBox::NoButtons);
		if (key != u"hops") input->setSuffix(tr(" KiB"));
		const auto caption = label(title);
		caption->setBuddy(input);
		const auto row = new QWidget();
		const auto controls = new QHBoxLayout(row);
		controls->setContentsMargins(0, 0, 0, 0);
		controls->setSpacing(0);
		const auto step = [&](bool up) {
			const auto action = button(up ? u"+"_q : u"−"_q, key + (up ? u"Up"_q : u"Down"_q));
			action->setAccessibleName(up ? tr("Increase %1").arg(title) : tr("Decrease %1").arg(title));
			action->setFixedSize(st::button, st::button);
			connect(action, &QPushButton::clicked, input,
				up ? &QSpinBox::stepUp : &QSpinBox::stepDown);
			controls->addWidget(action);
		};
		step(false);
		controls->addWidget(input, 1);
		step(true);
		limits->addRow(caption, row);
		return input;
	};
	const auto hops = limit(u"hops"_q, tr("Maximum hops"), 1, 7);
	const auto pictures = limit(u"picture_kib"_q, tr("Photo size limit"), 0, 256);
	pictures->setSpecialValueText(tr("Off"));
	const auto budget = limit(u"budget_kib_hour"_q, tr("Hourly data limit"), 16, 16384);
	const auto update = [=] {
		const auto active = friends->isChecked() || (!bitChat->isHidden() && bitChat->isChecked());
		pictures->parentWidget()->setEnabled(friends->isChecked());
		hops->parentWidget()->setEnabled(active);
		budget->parentWidget()->setEnabled(active);
	};
	connect(bitChat, &QCheckBox::toggled, popup, update);
	connect(friends, &QCheckBox::toggled, popup, update);
	update();
	const auto debug = settingCheck(relayBox, u"debug"_q, tr("Debug mode"), flag(initial, "debug"));
	debug->setVisible(initial.contains(u"debug"_q));
	if (initial.contains(u"debug"_q)) relayBox->addWidget(label(
		tr("Shows a privacy note in Message info."), u"meta"_q, true));
	feedbackSettings(box, popup);
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto cancel = button(tr("Cancel"), u"cancelMesh"_q);
	connect(cancel, &QPushButton::clicked, popup, &QDialog::reject);
	actions->addWidget(cancel);
	const auto save = button(tr("Save"), u"saveMesh"_q, u"primary"_q);
	save->setDefault(true);
	actions->addWidget(save);
	whole->addLayout(actions);
	connect(save, &QPushButton::clicked, popup, [=, this] {
		if (dialog != popup) return;
		if (looks->currentIndex() != QSettings().value(u"appearance"_q, 0).toInt()) {
			QSettings().setValue(u"appearance"_q, looks->currentIndex());
			theme();
		}
		if (!relayAvailable) { popup->accept(); return; }
		if (!online || meshOptions.isEmpty()) return;
		auto changes = QJsonObject();
		for (const auto check : { friends, bitChat, debug }) {
			const auto key = check->objectName();
			if (initial.value(key).toBool() != check->isChecked()) changes.insert(key, check->isChecked());
		}
		for (const auto input : { hops, pictures, budget }) {
			const auto key = input->objectName();
			if (initial.value(key).toInt() != input->value()) changes.insert(key, input->value());
		}
		if (changes.isEmpty()) {
			popup->accept();
			return;
		}
		popup->setEnabled(false);
		const auto guard = QPointer<QDialog>(popup);
		send(u"set_mesh"_q, changes, [guard, this](bool ok, QJsonObject data) {
			if (ok) applyMesh(data);
			if (!guard) return;
			guard->setEnabled(true);
			if (ok) guard->accept();
		});
	});
	popup->show();
}
