#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtGui/QClipboard>
#include <QtWidgets/QApplication>

using namespace ChatUi;

// The person’s own devices: which ones use this profile, one that wants to join, and joining from here.

namespace {

QJsonObject offered(const QJsonObject &data, const QString &command) {
	for (const auto value : data[u"actions"].toArray()) {
		if (value[u"action"].toString() == command) return value.toObject();
	}
	return {};
}

QDialog *sheet(QWidget *parent, const QString &name, const QString &title) {
	const auto popup = new QDialog(parent);
	popup->setObjectName(name);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(title);
	popup->setWindowModality(Qt::WindowModal);
	return popup;
}

}

bool ChatWindow::State::joining() const {
	static const auto busy = QStringList{ u"waiting"_q, u"checking"_q, u"wrong_code"_q, u"not_reached"_q,
		u"denied"_q, u"expired"_q, u"too_many_attempts"_q };
	return busy.contains(str(linking.join, "state"));
}

// What offers the profile of another device here, or nothing where the library doesn’t.
QPushButton *ChatWindow::State::existingButton() {
	const auto offer = obj(linking.offer.isEmpty() ? obj(inbox, "join") : linking.offer, "action");
	if (!joining() && offer.isEmpty()) return nullptr;
	return control(u"useExisting"_q, joining() ? tr("Continue linking") : tr("Use my existing profile…"),
		[=, this] {
			if (joining() || str(offer, "action") == u"open_join") joinPage();
			else if (str(offer, "action") == u"reset_friends") startOver(true);
		});
}

// Deletes this Mac’s profile. Never without the person’s yes to what goes.
void ChatWindow::State::startOver(bool join) {
	if (!online) return;
	if (!currentCall.isEmpty() || waitingForDial) return notify(tr("Finish the call first."));
	const auto owner = account;
	// Which groups the person leaves with that, and which ones end for everybody.
	const auto offer = obj(linking.offer.isEmpty() ? obj(inbox, "join") : linking.offer, "action");
	const auto groups = str(obj(offer, "confirm"), "groups");
	const auto own = idReady() ? tr("This Mac already has its own profile, %1.").arg(owner) : tr("This Mac already has its own profile.");
	const auto yes = join
		? confirm(tr("Use your existing profile on this Mac?"),
			own + u" "_q + tr("It is deleted for good, with its friends, chats, groups, folders, linked apps and unsent messages. Of the files you received, only those in your Downloads folder stay, so save any others you need first.")
				+ (groups.isEmpty() ? QString() : u"\n\n"_q + groups) + u"\n\n"_q + tr("Then you type the Friends ID of your existing profile and approve this Mac on your other device. The friends and chats of that profile come here."),
			tr("Delete and Continue"))
		: confirm(tr("Start over on this Mac?"),
			tr("The chats, folders, linked apps and unsent messages on this Mac are deleted. Your other devices keep theirs. Of the files you received, only those in your Downloads folder stay, so save any others you need first."),
			tr("Start Over"));
	if (!yes || !online || account != owner) return;
	linking.resume = false;
	linking.error.clear();
	if (dialog) dialog->setEnabled(false);
	send(u"reset_friends"_q, {{ u"confirm"_q, u"reset"_q }}, [=, this](bool ok, QJsonObject error) {
		if (!ok) {
			if (dialog) dialog->setEnabled(true);
			return linkingFailed(error);
		}
		forgetTranslationKey(owner);
		forgetTalks(owner);
		drafts.clear();
		saveDrafts();
		linking.resume = join;
		// The library starts again as someone new. The window follows as after any lost connection.
	});
}

void ChatWindow::State::linkingFailed(const QJsonObject &error) {
	const auto code = str(error, "code");
	const auto message = str(error, "message");
	linking.error = code == u"id_is_yours" ? tr("That’s this Mac’s own Friends ID. Enter the one from your other device.")
		: code == u"not_found" ? tr("This device or request is no longer available.")
		: !message.isEmpty() ? message : tr("Couldn’t complete that action. Try again.");
	linking.drawnPage = linking.drawnJoin = {};
	renderDevices();
	renderJoin();
}

void ChatWindow::State::linkingSend(const QString &command, const QJsonObject &fields, std::function<void()> done) {
	if (linking.busy) return;
	linking.busy = true;
	linking.error.clear();
	send(command, fields, [=, this](bool ok, QJsonObject error) {
		linking.busy = false;
		if (!ok) return linkingFailed(error);
		if (done) done();
		linking.drawnPage = linking.drawnJoin = {};
		renderDevices();
		renderJoin();
	});
}

void ChatWindow::State::devicesPage() {
	if (!online || dialog || (!currentCall.isEmpty() && !compact)) return;
	if (profileToken.isEmpty()) profile();
	clearAlerts(u"join"_q);
	const auto popup = sheet(w, u"devicesDialog"_q, tr("Devices"));
	dialog = linking.page = popup;
	popup->resize(st::columnWidth, st::dialogHeight);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	const auto view = scroll(u"devicesList"_q, &linking.rows);
	linking.rows->setSpacing(st::inset);
	linking.rows->setContentsMargins(0, 0, st::inset, 0);
	box->addWidget(view, 1);
	box->addWidget(control(u"devicesDone"_q, tr("Done"), [this] { if (linking.page) linking.page->reject(); }));
	linking.renaming = linking.copied = false;
	linking.copying = 0;
	linking.armed.clear();
	linking.error.clear();
	linking.drawnPage = {};
	renderDevices();
	popup->show();
}

QWidget *ChatWindow::State::requestCard(const QJsonObject &request) {
	const auto key = str(request, "join_id");
	const auto card = panel(u"card"_q);
	const auto box = new QVBoxLayout(card);
	box->setSpacing(st::gap);
	box->addWidget(label(str(request, "title"), u"name"_q, true));
	const auto code = str(request, "code");
	if (code.isEmpty()) {
		box->addWidget(label(str(request, "subtitle"), u"meta"_q, true));
	} else {
		const auto digits = label(code, u"heading"_q);
		digits->setObjectName(u"joinCode"_q);
		digits->setAlignment(Qt::AlignCenter);
		digits->setAccessibleName(str(request, "code_accessibility_label"));
		box->addWidget(digits);
		box->addWidget(label(str(request, "code_note"), u"meta"_q, true));
	}
	const auto actions = new QHBoxLayout();
	actions->addStretch();
	const auto deny = offered(request, u"deny_join"_q);
	if (!deny.isEmpty()) {
		const auto arm = obj(deny, "arm");
		const auto armed = !arm.isEmpty() && linking.armed == key;
		const auto refuse = control(u"deny_join"_q, armed ? str(arm, "label") : str(deny, "label"), [=, this] {
			if (!arm.isEmpty() && linking.armed != key) {
				linking.armed = key;
				QTimer::singleShot(std::max(1, arm[u"seconds"].toInt(4)) * 1000, this, [=, this] {
					if (linking.armed != key) return;
					linking.armed.clear();
					renderDevices();
				});
				return renderDevices();
			}
			linking.armed.clear();
			linkingSend(u"deny_join"_q, {{ u"join_id"_q, key }});
		});
		if (armed) refuse->setAccessibleName(str(arm, "accessibility_label"));
		actions->addWidget(refuse);
	}
	const auto approve = offered(request, u"approve_join"_q);
	if (!approve.isEmpty()) {
		actions->addWidget(control(u"approve_join"_q, str(approve, "label"),
			[=, this] { linkingSend(u"approve_join"_q, {{ u"join_id"_q, key }}); }, true));
	}
	box->addLayout(actions);
	return card;
}

QWidget *ChatWindow::State::deviceCard(const QJsonObject &device) {
	const auto card = panel(u"card"_q);
	const auto box = new QVBoxLayout(card);
	box->setSpacing(st::gap);
	const auto line = new QHBoxLayout();
	const auto about = new QVBoxLayout();
	about->setSpacing(st::unit);
	about->addWidget(label(str(device, "name"), u"name"_q, true));
	about->addWidget(label(str(device, "detail"), u"meta"_q, true));
	line->addLayout(about, 1);
	box->addLayout(line);
	const auto rename = obj(device, "rename");
	const auto remove = obj(device, "remove");
	if (!rename.isEmpty() && !linking.renaming) {
		line->addWidget(control(u"renameDevice"_q, tr("Rename"), [=, this] {
			linking.renaming = true;
			linking.name = str(device, "name");
			renderDevices();
			if (const auto field = linking.page ? linking.page->findChild<QLineEdit*>(u"deviceName"_q) : nullptr) {
				field->setFocus();
				field->selectAll();
			}
		}));
	} else if (!rename.isEmpty()) {
		const auto editing = new QHBoxLayout();
		const auto field = new QLineEdit(linking.name);
		field->setObjectName(u"deviceName"_q);
		field->setAccessibleName(tr("Device name"));
		field->setPlaceholderText(tr("Device name"));
		field->setMaxLength(rename[u"max_bytes"].toInt(64));
		connect(field, &QLineEdit::textEdited, this, [this](const QString &text) { linking.name = text; });
		editing->addWidget(field, 1);
		editing->addWidget(control(u"cancelRename"_q, tr("Cancel"), [this] {
			linking.renaming = false;
			renderDevices();
		}));
		const auto save = control(u"saveDevice"_q, tr("Save"), [this] {
			linkingSend(u"rename_device"_q, {{ u"name"_q, linking.name.trimmed() }}, [this] { linking.renaming = false; });
		}, true);
		connect(field, &QLineEdit::returnPressed, save, &QPushButton::click);
		editing->addWidget(save);
		box->addLayout(editing);
	}
	if (!remove.isEmpty()) {
		line->addWidget(control(u"revoke_device"_q, tr("Remove…"), [=, this] {
			const auto owner = account;
			const auto ask = obj(remove, "confirm");
			const auto key = str(remove, "device_id");
			const auto copy = obj(obj(ask, "files"), "action");
			auto first = false;
			const auto sure = confirm(str(ask, "title"), str(ask, "body"), tr("Remove"), str(copy, "label"), &first);
			// The list may have changed while the question was open.
			if (!online || account != owner) return;
			if (first) return linkingSend(u"copy_from_devices"_q, {{ u"device_id"_q, key }});
			if (!sure) return;
			for (const auto value : obj(profileData, "devices")[u"rows"].toArray()) {
				if (str(obj(value.toObject(), "remove"), "device_id") != key) continue;
				return linkingSend(u"revoke_device"_q, {{ u"device_id"_q, key }});
			}
			linkingFailed({{ u"code"_q, u"not_found"_q }});
		}));
	}
	return card;
}

void ChatWindow::State::renderDevices() {
	if (!linking.page) return;
	const auto devices = obj(profileData, "devices");
	const auto requests = inbox[u"join_requests"].toArray();
	const auto removed = !obj(inbox, "removed").isEmpty();
	const auto now = QJsonObject{ { u"devices"_q, devices }, { u"requests"_q, requests }, { u"removed"_q, removed },
		{ u"offer"_q, linking.offer }, { u"join"_q, joining() }, { u"renaming"_q, linking.renaming },
		{ u"armed"_q, linking.armed }, { u"error"_q, linking.error },
		{ u"id"_q, str(obj(profileData, "id"), "state") } };
	if (now == linking.drawnPage) return;
	linking.drawnPage = now;
	const auto rows = linking.rows;
	const auto old = linking.page->findChild<QLineEdit*>(u"deviceName"_q);
	// Up to build 39 every Mac was called “Computer”. No help beside another one.
	for (const auto value : devices[u"rows"].toArray()) {
		const auto device = value.toObject();
		const auto name = ChatPreview::computerName();
		if (linking.named || !flag(device, "this_computer") || str(device, "name") != u"Computer" || name.isEmpty()) continue;
		linking.named = true;
		send(u"rename_device"_q, {{ u"name"_q, name }});
	}
	const auto typing = old && old->hasFocus();
	const auto cursor = old ? old->cursorPosition() : 0;
	if (old) old->setObjectName({});
	clear(rows);
	if (!linking.error.isEmpty()) rows->addWidget(label(linking.error, u"warning"_q, true));
	if (removed) rows->addWidget(removedCard());
	if (!requests.isEmpty()) {
		rows->addWidget(label(tr("Link requests"), u"section"_q));
		for (const auto value : requests) rows->addWidget(requestCard(value.toObject()));
	}
	rows->addWidget(label(tr("Your devices"), u"section"_q));
	if (devices.isEmpty()) rows->addWidget(label(tr("Loading devices…"), u"meta"_q));
	for (const auto value : devices[u"rows"].toArray()) rows->addWidget(deviceCard(value.toObject()));
	const auto files = obj(devices, "files");
	const auto count = int(devices[u"rows"].toArray().size());
	// Nothing left to copy. With a device gone, its files may be gone too.
	if (!files.isEmpty()) linking.copied = false;
	else if (linking.copying == count && count > 0) linking.copied = true;
	linking.copying = flag(files, "copying") ? count : 0;
	if (!files.isEmpty()) {
		const auto line = new QWidget();
		const auto place = new QHBoxLayout(line);
		place->setContentsMargins(0, 0, 0, 0);
		const auto about = label(str(files, "label"), u"meta"_q, true);
		about->setObjectName(u"deviceFiles"_q);
		place->addWidget(about, 1);
		const auto copy = obj(files, "action");
		if (!copy.isEmpty()) {
			place->addWidget(control(u"copyFromDevices"_q, str(copy, "label"), [=, this] {
				linkingSend(u"copy_from_devices"_q, flag(copy, "stop") ? QJsonObject{ { u"stop"_q, true } } : QJsonObject());
			}));
		}
		rows->addWidget(line);
	} else if (linking.copied) {
		const auto about = label(tr("Everything is copied. You’ll find the files in their chats on this Mac."), u"meta"_q, true);
		about->setObjectName(u"deviceFiles"_q);
		rows->addWidget(about);
	}
	if (const auto only = str(obj(devices, "only_here"), "label"); !only.isEmpty()) {
		rows->addWidget(label(only, u"meta"_q, true));
	}
	const auto friends = str(obj(devices, "add"), "friends_id");
	if (!friends.isEmpty()) {
		rows->addWidget(label(tr("Link another device"), u"section"_q));
		rows->addWidget(label(tr("On your other device, open SZ Chat and go to Devices. On phones and tablets it is in Settings. Choose Use my existing profile, or Link a device on iPhone or iPad. Enter this Friends ID there, then approve the device here."),
			u"meta"_q, true));
		const auto line = new QWidget();
		const auto place = new QHBoxLayout(line);
		place->setContentsMargins(0, 0, 0, 0);
		const auto shown = label(friends, u"title"_q, true);
		shown->setObjectName(u"linkId"_q);
		shown->setTextInteractionFlags(Qt::TextSelectableByMouse);
		place->addWidget(shown, 1);
		place->addWidget(control(u"copyLinkId"_q, tr("Copy"), [=, this] {
			QApplication::clipboard()->setText(friends);
			if (const auto copied = linking.page->findChild<QPushButton*>(u"copyLinkId"_q)) copied->setText(tr("Copied"));
		}));
		rows->addWidget(line);
		if (str(obj(profileData, "id"), "state") == u"waiting") {
			const auto note = label(tr("This ID only works on the same Wi-Fi for now. SZ Chat keeps trying to change that by itself."),
				u"meta"_q, true);
			note->setObjectName(u"linkIdNote"_q);
			rows->addWidget(note);
		}
	}
	if (const auto existing = removed ? nullptr : existingButton()) {
		rows->addWidget(label(tr("Your existing profile"), u"section"_q));
		rows->addWidget(label(tr("Already use SZ Chat on another device? Use that profile on this Mac."), u"meta"_q, true));
		rows->addWidget(existing, 0, Qt::AlignLeft);
	}
	rows->addStretch();
	showAll(rows);
	if (typing) {
		if (const auto field = linking.page->findChild<QLineEdit*>(u"deviceName"_q)) {
			field->setFocus();
			field->setCursorPosition(cursor);
		}
	}
}

// Another of the person’s devices removed this Mac.
QWidget *ChatWindow::State::removedCard() {
	const auto card = panel(u"card"_q);
	const auto box = new QVBoxLayout(card);
	box->setSpacing(st::gap);
	box->addWidget(label(tr("This Mac was removed from your profile"), u"name"_q, true));
	box->addWidget(label(tr("It no longer sends or receives messages. You can still read the chats here. To use SZ Chat on this Mac again, start over."),
		u"meta"_q, true));
	box->addWidget(control(u"startOver"_q, tr("Start Over…"), [this] { startOver(false); }), 0, Qt::AlignLeft);
	return card;
}

void ChatWindow::State::joinPage() {
	if (!online || (!currentCall.isEmpty() && !compact)) return;
	if (dialog && dialog == linking.page) dialog->reject();
	if (dialog) return;
	const auto popup = sheet(w, u"joinDialog"_q, tr("Use my existing profile"));
	dialog = linking.sheet = popup;
	popup->setFixedWidth(st::columnWidth);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	linking.steps = new QVBoxLayout();
	linking.steps->setSpacing(st::inset);
	box->addLayout(linking.steps);
	linking.error.clear();
	linking.drawnJoin = {};
	renderJoin();
	popup->show();
}

void ChatWindow::State::renderJoin() {
	if (!linking.sheet) return;
	const auto state = str(linking.join, "state");
	const auto route = str(linking.join, "error");
	const auto now = QJsonObject{ { u"join"_q, linking.join }, { u"error"_q, linking.error }, { u"busy"_q, linking.busy } };
	if (now == linking.drawnJoin) return;
	const auto before = str(obj(linking.drawnJoin, "join"), "state");
	linking.drawnJoin = now;
	const auto steps = linking.steps;
	const auto old = linking.sheet->findChild<QLineEdit*>(u"joinField"_q);
	const auto kept = old && (before.isEmpty() || before == state || (!before.isEmpty() && state != u"idle" && before != u"idle"))
		? old->text() : QString();
	if (old) old->setObjectName({});
	clear(steps);
	const auto title = str(linking.join, "title");
	steps->addWidget(label(state == u"waiting" || state == u"checking" || state == u"wrong_code" || state == u"not_reached"
		? tr("Approve this Mac") : state == u"joined" ? tr("This Mac now uses your profile")
		: title.isEmpty() ? tr("Use your existing profile") : title, u"title"_q, true));
	const auto message = state == u"idle" ? tr("Enter the Friends ID from your other device. Android calls it your username.")
		: state == u"waiting" || state == u"wrong_code" || state == u"not_reached"
			? tr("Open Devices in SZ Chat on your other device and choose Approve. Then enter the code it shows.")
		: state == u"checking" ? tr("Checking the code…")
		: state == u"joined" ? tr("Your friends and chats arrive while your other device is nearby or online.")
		: str(linking.join, "message");
	steps->addWidget(label(message, u"meta"_q, true));
	auto error = linking.error;
	if (error.isEmpty() && state == u"not_reached") {
		error = tr("Your other device didn’t answer. Open SZ Chat there, then enter the code again.");
	} else if (error.isEmpty()) {
		error = route;
	}
	// Nobody has approved this Mac for a while.
	if (error.isEmpty()) error = str(linking.join, "hint");
	const auto actions = new QWidget();
	const auto line = new QHBoxLayout(actions);
	line->setContentsMargins(0, 0, 0, 0);
	line->addStretch();
	const auto close = [this] { if (linking.sheet) linking.sheet->reject(); };
	const auto field = [&](const QString &name, const QString &shown) {
		const auto result = new QLineEdit(kept);
		result->setObjectName(u"joinField"_q);
		result->setAccessibleName(name);
		result->setPlaceholderText(shown);
		steps->addWidget(result);
		return result;
	};
	QLineEdit *typed = nullptr;
	const auto idle = !obj(linking.join, "id_field").isEmpty();
	const auto code = !obj(linking.join, "code_field").isEmpty();
	if (idle) {
		typed = field(tr("Friends ID"), tr("Friends ID"));
		typed->setMaxLength(129);
		line->addWidget(control(u"closeJoin"_q, tr("Cancel"), close));
		const auto go = control(u"join_profile"_q, tr("Continue"), [=, this] {
			auto value = typed->text().trimmed();
			if (value.startsWith('@')) value.remove(0, 1);
			// The other device may be in the same room. macOS asks for the local network here, where the reason is plain.
			send(u"activate"_q, {});
			linkingSend(u"join_profile"_q, {{ u"friends_id"_q, value }});
		}, true);
		const auto check = [=] { go->setEnabled(!typed->text().trimmed().isEmpty()); };
		connect(typed, &QLineEdit::textChanged, go, check);
		connect(typed, &QLineEdit::returnPressed, go, &QPushButton::click);
		check();
		line->addWidget(go);
	} else if (code) {
		const auto ready = flag(obj(linking.join, "code_field"), "enabled");
		typed = field(tr("8-digit code"), tr("8-digit code"));
		typed->setMaxLength(16);
		typed->setEnabled(ready);
		const auto digits = [=] {
			auto result = QString();
			for (const auto c : typed->text()) if (c >= '0' && c <= '9') result += c;
			return result;
		};
		const auto go = control(u"enter_join_code"_q, tr("Join"),
			[=, this] { linkingSend(u"enter_join_code"_q, {{ u"code"_q, digits() }}); }, true);
		const auto check = [=] { go->setEnabled(ready && digits().size() == 8); };
		connect(typed, &QLineEdit::textChanged, go, check);
		connect(typed, &QLineEdit::returnPressed, go, &QPushButton::click);
		check();
		line->addWidget(control(u"cancel_join"_q, tr("Cancel"), [=, this] { linkingSend(u"cancel_join"_q, {}, close); }));
		line->addWidget(go);
	} else {
		if (!offered(linking.join, u"cancel_join"_q).isEmpty()) {
			line->addWidget(control(u"cancel_join"_q, tr("Cancel"), [=, this] { linkingSend(u"cancel_join"_q, {}, close); }));
		}
		const auto again = offered(linking.join, u"join_profile"_q);
		if (!again.isEmpty()) {
			line->addWidget(control(u"joinAgain"_q, tr("Start again"), [=, this] {
				linkingSend(u"join_profile"_q, {{ u"friends_id"_q, str(again, "friends_id") }});
			}, true));
		}
		if (state == u"joined") line->addWidget(control(u"joinDone"_q, tr("Done"), close, true));
	}
	if (!error.isEmpty()) steps->addWidget(label(error, u"warning"_q, true));
	steps->addWidget(actions);
	showAll(steps);
	const auto box = linking.sheet->layout();
	box->activate();
	linking.sheet->setFixedHeight(box->totalHeightForWidth(st::columnWidth));
	if (typed) typed->setFocus();
}
