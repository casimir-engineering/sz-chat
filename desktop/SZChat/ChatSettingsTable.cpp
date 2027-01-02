#include "ChatAgent.h"
#include "ChatBackground.h"
#include "ChatSettingsSearch.h"
#include "ChatTranslator.h"
#include "ChatWindowState.h"

#include <QtWidgets/QCheckBox>
#include <QtWidgets/QComboBox>

using namespace ChatUi;

namespace {

QString joined(const QStringList &parts) {
	return parts.join(u" › "_q);
}

}

// Every setting that is on this computer now, in the order of the pages. A new one gets one line here: the title it has on
// its page, other words people may look for, the likeliest first, the name of its widget, and when it is there.
QList<SettingsEntry> ChatWindow::State::settingsTable() {
	auto result = QList<SettingsEntry>();
	const auto find = [](QWidget *in, const QString &name) { return in ? in->findChild<QWidget*>(name) : nullptr; };
	const auto shown = [&](const QString &name) {
		const auto view = find(profilePage, name);
		return view && !view->isHidden() && view->isEnabled();
	};
	const auto add = [&](SettingsPlace place, const QString &title, const QStringList &path, const QString &words, const QString &at = {}, bool here = true) {
		if (here && !title.isEmpty()) result.append({ place, title, joined(path), words, at });
	};
	// Found by its title, where it has no name.
	const auto byTitle = u"="_q;

	using P = SettingsPlace;
	const auto looks = tr("Appearance");
	add(P::Settings, looks, {}, u"theme look design style colors colours dark light night mode"_q, u"appearance"_q);
	const auto modes = appearances();
	const auto modeWords = QStringList{ u"automatic theme computer default"_q, u"white bright day theme mode"_q, u"night black theme mode"_q,
		u"sunrise evening automatic theme"_q };
	for (auto i = 0; i != modes.size(); ++i) add(P::Settings, modes[i], { looks }, modeWords.value(i), u"appearance"_q);
	const auto background = tr("Chat background");
	auto tones = QStringList();
	for (const auto &tone : ChatBackground::tones()) tones.append(tone.name);
	add(P::Background, background, { looks }, u"wallpaper picture photo image colors colours "_q + tones.join(u' '));
	const auto photo = ChatBackground::chosen() == u"photo"_q;
	add(P::Background, photo ? tr("Choose another photo…") : tr("Choose a photo…"), { looks, background },
		u"wallpaper picture image background"_q, u"backgroundPhoto"_q);
	add(P::Background, tr("Blur the photo"), { looks, background }, u"wallpaper picture background soft unsharp"_q, u"backgroundBlur"_q, photo);
	add(P::Settings, tr("Plugins"), {}, u"marketplace bitchat install disable nearby bluetooth"_q, u"pluginsSettings"_q);
	const auto relay = tr("Mesh relay");
	const auto settings = dialog && dialog->objectName() == u"meshDialog"_q ? dialog.data() : sought.home.data();
	const auto there = [&](const QString &name) {
		const auto view = find(settings, name);
		return view && !view->isHidden();
	};
	if (there(u"meshRelaySettings"_q)) {
		add(P::Settings, relay, {}, u"nearby forward pass on share network"_q, byTitle);
		add(P::Settings, tr("SZ Chat"), { relay }, u"forward nearby pass on friends"_q, u"friends"_q);
		add(P::Settings, tr("BitChat over Bluetooth"), { relay }, u"forward nearby pass on"_q, u"bitchat"_q, there(u"bitchat"_q));
		add(P::Settings, tr("Maximum hops"), { relay }, u"distance range"_q, u"hops"_q);
		add(P::Settings, tr("Photo size limit"), { relay }, u"picture image kib"_q, u"picture_kib"_q);
		add(P::Settings, tr("Hourly data limit"), { relay }, u"traffic size hour network kib"_q, u"budget_kib_hour"_q);
		add(P::Settings, tr("Debug mode"), { relay }, u"privacy note developer"_q, u"debug"_q, there(u"debug"_q));
	}
	const auto opinion = tr("Feedback");
	add(P::Settings, tr("Feedback button"), { opinion }, u"hide show"_q, u"feedbackButton"_q, feedback.supported);
	add(P::Settings, tr("Send feedback"), { opinion }, u"help support contact problem bug report idea question"_q, u"giveFeedback"_q, feedback.supported);

	const auto me = tr("My profile");
	add(P::Profile, me, {}, u"account me name picture photo avatar id"_q);
	const auto update = profilePage->findChild<QPushButton*>(u"appUpdate"_q);
	if (update) add(P::Profile, update->text(), { me }, u"check for updates version build new upgrade install about"_q, u"appUpdate"_q, shown(u"appUpdate"_q));
	add(P::Profile, tr("Change picture"), { me }, u"photo avatar image animal camera"_q, u"changeOwnPicture"_q);
	add(P::Profile, tr("Show QR code"), { me }, u"scan id share add friend"_q, u"showOwnCode"_q);
	const auto called = str(profileToken.isEmpty() ? obj(inbox, "footer") : obj(profileData, "name"), profileToken.isEmpty() ? "name" : "value");
	add(P::Profile, called.isEmpty() ? tr("Set name") : tr("Edit name"), { me }, u"rename change nickname display"_q, u"editName"_q);
	add(P::Profile, tr("Add friends"), { me }, u"new contact invite link id people"_q, u"profileAdd"_q);
#ifdef Q_OS_WIN
	add(P::Profile, tr("Open SZ Chat when I sign in to Windows"), { me }, u"start startup autostart automatic boot login"_q, u"startWithWindows"_q);
#endif

	if (shown(u"notificationSettings"_q)) {
		const auto page = tr("Notifications and sounds");
		add(P::Alerts, page, { me }, u"alerts ring tone mute silent push messages"_q);
		add(P::Alerts, tr("Message notifications"), { me, page }, u"alerts on off push mute silent"_q, u"allowAlerts"_q);
		add(P::Alerts, tr("Show names and photos"), { me, page }, u"notifications hide private sender"_q, u"alertNames"_q);
		add(P::Alerts, tr("Show message previews"), { me, page }, u"notifications content text hide private"_q, u"alertPreview"_q);
		add(P::Alerts, tr("Message sounds"), { me, page }, u"notifications tone mute silent"_q, u"alertSound"_q);
		add(P::Alerts, tr("Incoming call sound"), { me, page }, u"ring ringtone tone mute silent calls"_q, u"callSound"_q);
		add(P::Alerts, tr("Show unread chat count"), { me, page }, u"badge number icon notifications"_q, u"alertBadge"_q);
	}

	if (shown(u"privacySettings"_q)) {
		const auto page = str(presence.settings, "label");
		add(P::Privacy, page, { me }, u"privacy private security hide online status"_q);
		for (const auto &[key, words] : { std::pair(u"read"_q, u"receipts seen ticks privacy hide"_q),
				std::pair(u"typing"_q, u"writing recording status privacy hide"_q), std::pair(u"last_seen"_q, u"online status active time privacy hide"_q) }) {
			add(P::Privacy, str(obj(presence.settings, qPrintable(key)), "label"), { me, page }, words, key);
		}
	}

	if (translation.supported && shown(u"translationSettings"_q)) {
		const auto page = tr("Translation");
		const auto &now = translation.state;
		const auto on = flag(now, "on");
		add(P::Translation, page, { me }, u"language translate foreign english chinese"_q);
		add(P::Translation, tr("Translate messages"), { me, page }, u"language foreign automatic"_q, u"translateMessages"_q, !now.isEmpty());
		add(P::Translation, tr("My language"), { me, page }, u"translate into english chinese"_q, u"translateTo"_q, on);
		add(P::Translation, tr("Translated by"), { me, page }, u"service provider server engine openrouter"_q, u"translateEngine"_q, on);
		const auto paid = on && str(now, "engine") == u"openrouter";
		add(P::Translation, tr("Model"), { me, page }, u"ai translate"_q, u"translateModel"_q, paid);
		add(P::Translation, tr("OpenRouter key"), { me, page }, u"api password credit translate"_q, u"translateKey"_q, paid);
		add(P::Translation, tr("Translate all chats"), { me, page }, u"language automatic every"_q, u"translateAll"_q, on && translation.single);
		auto known = QStringList();
		for (const auto value : now[u"languages"].toArray()) known.append(value.toString());
		const auto to = str(now, "to").isEmpty() ? ownLanguage(known) : str(now, "to");
		const auto writes = on && canWriteTranslated();
		add(P::Translation, tr("Only translate messages with Chinese characters"), { me, page }, u"language"_q, u"translateChinese"_q,
			writes && !to.startsWith(u"zh"));
		add(P::Translation, tr("Translate button when writing"), { me, page }, u"language send reply"_q, u"translateWritingOn"_q, writes);
		add(P::Translation, tr("Never translate"), { me, page }, u"language skip exceptions"_q, byTitle, on);
	}

	if (shown(u"languages"_q)) {
		const auto page = tr("Languages on this Mac");
		add(P::Languages, page, { me }, u"language download translate voice speech"_q);
		add(P::Languages, tr("Translating messages"), { me, page }, u"language download remove translation"_q, byTitle,
			translation.supported && ChatTranslator::offered());
		add(P::Languages, tr("Text of voice messages"), { me, page }, u"language download remove speech transcript write down"_q, byTitle, voiceText.supported);
	}

	if (shown(u"filesSettings"_q)) {
		const auto page = tr("Photos and files");
		add(P::Files, page, { me }, u"storage space memory disk download media videos"_q);
		add(P::Files, tr("Download automatically"), { me, page }, u"auto media photos videos files size"_q, u"autoFiles"_q, !obj(autoFiles, "wifi").isEmpty());
		add(P::Files, tr("Space used on this computer"), { me, page }, u"storage memory disk full size"_q, byTitle, storage);
		add(P::Files, tr("By chat"), { me, page }, u"storage space photos files clear delete size chats"_q, byTitle, storage && sought.chats > 0);
		add(P::Files, tr("Delete photos and files…"), { me, page }, u"clear free space cache storage remove clean"_q, u"clearAll"_q, storage && sought.chats > 1);
	}

	{
		const auto page = tr("Devices");
		const auto own = obj(profileData, "devices");
		const auto rows = own[u"rows"].toArray();
		add(P::Devices, page, { me }, u"computer tablet phone desktop sync backup transfer move new"_q);
		add(P::Devices, tr("Link requests"), { me, page }, u"approve allow new device"_q, byTitle, !inbox[u"join_requests"].toArray().isEmpty());
		add(P::Devices, tr("Your devices"), { me, page }, u"rename remove unlink computer tablet phone name"_q, byTitle);
		add(P::Devices, str(obj(obj(own, "files"), "action"), "label"), { me, page }, u"copy photos files sync transfer"_q, u"copyFromDevices"_q);
		add(P::Devices, tr("Link another device"), { me, page }, u"add new computer tablet phone sync backup transfer move"_q, byTitle,
			own.isEmpty() ? idReady() : !str(obj(own, "add"), "friends_id").isEmpty());
		const auto removed = !obj(inbox, "removed").isEmpty();
		if (const auto existing = removed ? nullptr : std::unique_ptr<QPushButton>(existingButton())) {
			add(P::Devices, existing->text(), { me, page }, u"account restore backup move join device sign log in"_q, u"useExisting"_q);
		}
		add(P::Devices, tr("Start Over…"), { me, page }, u"reset delete account new"_q, u"startOver"_q, removed);
	}

	if (!plugin.apps.isEmpty()) {
		const auto page = tr("Linked apps");
		add(P::Apps, page, { tr("Plugins") }, u"connect unlink accounts history bots"_q);
		for (const auto value : plugin.apps) {
			const auto app = value.toObject();
			const auto name = str(app, "name"), key = str(app, "app_id");
			const auto linked = flag(app, "linked");
			add(P::Apps, (linked ? tr("Unlink %1") : tr("Link %1")).arg(name), { tr("Plugins"), page }, u"connect disconnect add remove account"_q, u"linkApp-"_q + key);
			add(P::Apps, tr("Translate all chats"), { tr("Plugins"), page, name }, u"language translation automatic"_q, u"translateApp-"_q + key,
				linked && translation.state.contains(u"apps"_q) && !withoutAi(app));
		}
		add(P::Apps, tr("Scan QR code"), { tr("Plugins"), page }, u"camera connect link add"_q, u"scanApp"_q, std::unique_ptr<QPushButton>(scanButton()) != nullptr);
	}

	if (supportsFolders) {
		const auto page = tr("Chat folders");
		add(P::Folders, page, {}, u"tabs groups sort order organize"_q);
		add(P::Folders, tr("New folder"), { page }, u"create add make"_q, u"newFolder"_q);
		// While it works, its settings stay closed.
		if (!assistantAgentId.isEmpty() && !agent->working()) {
			const auto page = tr("Agent settings");
			const auto above = tr("Assistant");
			add(P::Agent, page, { above }, u"ai bot agent options"_q);
			add(P::Agent, tr("Name"), { above, page }, u"ai bot rename agent"_q, u"assistantAgentName"_q);
			add(P::Agent, tr("Model"), { above, page }, u"ai bot choose change agent"_q, u"assistantModel"_q);
			add(P::Agent, tr("OpenRouter key"), { above, page }, u"ai api password credit"_q, u"assistantKeyState"_q);
			const auto can = tr("What it can do");
			add(P::Agent, can, { above, page }, u"ai permissions abilities allow rights"_q, byTitle);
			for (const auto &one : ChatAgent::abilities()) {
				add(P::Agent, one.title, { above, page, can }, u"ai permissions allow"_q, u"assistantCan-"_q + one.key);
			}
			add(P::Access, tr("What it can read"), { above }, u"ai permissions chats access privacy allow"_q, {}, agent->rights().can(u"read"_q));
			add(P::Agent, tr("Ask me again"), { above, page }, u"ai permissions confirm allowed without asking"_q, u"assistantAskAgain"_q, agent->asksLess());
			add(P::Agent, tr("Clear assistant chat"), { above, page }, u"ai delete history erase new"_q, u"assistantClearTalk"_q, !talk.turns.isEmpty());
			add(P::Agent, tr("Delete agent"), { above, page }, u"ai remove bot"_q, u"assistantDeleteAgent"_q);
		}
	}
	add(P::Notices, tr("Open-source licenses"), { me }, u"legal copyright about source code"_q);
	return result;
}
