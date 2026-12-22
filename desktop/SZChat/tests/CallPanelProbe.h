#pragma once

#ifndef SZCHAT_LOCAL_ONLY
#error "Call panel fixtures require the isolated test build"
#endif

#include "../ChatCallPanel.h"

#include <QtCore/QDir>
#include <QtCore/QEventLoop>
#include <QtCore/QJsonArray>
#include <QtWidgets/QMenu>
#include <QtGui/QPainter>
#include <QtWidgets/QApplication>

inline void runCallPanelProbe(const QDir &output) {
	using Action = ChatCallPanel::Action;
	const auto require = [](bool ok, const char *reason) {
		if (!ok) qFatal("Call UI fixture failed: %s", reason);
	};
	auto view = ChatCallPanel();
	view.resize(st::windowWidth, st::windowHeight);
	view.show();
	const auto wait = [] {
		QApplication::processEvents(QEventLoop::ExcludeUserInputEvents);
	};
	auto call = QJsonObject{
		{ "state", "incoming" }, { "conversation_id", "c_mei" }, { "call_id", "demo_1" },
		{ "name", "Mei Lin" }, { "route", "lan" }, { "available", true },
	};
	const auto update = [&] {
		view.setCall(call, { { "color", "#398076" }, { "initials", "ML" } });
		wait();
	};
	auto events = QList<Action>();
	view.perform = [&](Action action) {
		events.append(action);
		switch (action) {
		case Action::Answer: call["state"] = "active"; break;
		case Action::End: call["state"] = "idle"; break;
		case Action::Mute: call["muted"] = true; break;
		case Action::Unmute: call["muted"] = false; break;
		case Action::CameraOn: call["camera"] = true; break;
		case Action::CameraOff: call["camera"] = false; break;
		case Action::ScreenOn: call["screen"] = true; break;
		case Action::ScreenOff: call["screen"] = false; break;
		case Action::View: call["viewing"] = true; break;
		case Action::Hide: call["viewing"] = false; break;
		case Action::Chats: break;
		}
		update();
	};
	const auto visible = [&](const QString &name) {
		const auto button = view.findChild<QAbstractButton*>(name);
		return button && button->isVisible() && button->isEnabled();
	};
	const auto click = [&](const QString &name) {
		require(visible(name), qPrintable(name));
		view.findChild<QAbstractButton*>(name)->click();
		wait();
	};
	const auto capture = [&](const QString &name) {
		const auto image = view.grab();
		require(image.save(output.filePath("desktop-call-" + name + ".png")), qPrintable(name));
	};
	const auto frame = [](QColor base) {
		auto frame = QImage(640, 360, QImage::Format_RGB32);
		frame.fill(base);
		auto p = QPainter(&frame);
		p.setRenderHint(QPainter::Antialiasing);
		p.setBrush(QColor(255, 255, 255, 145));
		p.setPen(Qt::NoPen);
		p.drawEllipse(262, 72, 116, 116);
		p.drawEllipse(185, 210, 270, 234);
		return frame;
	};
	const auto remote = frame(QColor(0x287D94));
	const auto local = frame(QColor(0x834F81));
	update();
	require(!view.active() && !visible("callCamera") && !visible("callScreen"), "No automatic capture");
	capture("incoming");
	click("endCall");
	require(events.last() == Action::End && !view.active(), "Decline");
	call["state"] = "incoming";
	call["call_id"] = "demo_2";
	update();
	click("answerCall");
	require(events.last() == Action::Answer && view.active() && view.canCollapse(), "Answer");
	require(!visible("callCamera") && !visible("viewVideo"), "Audio-only peer");
	click("muteCall");
	require(events.last() == Action::Mute, "Mute");
	click("muteCall");
	require(events.last() == Action::Unmute, "Unmute");
	call["video_ready"] = true;
	call["video_send_codec"] = "avc";
	call["video_receive_codec"] = "hevc";
	call["video_kind"] = "camera";
	update();
	const auto stage = view.findChild<QWidget*>("callStage");
	require(stage, "Call stage");
	const auto before = stage->grab().toImage();
	view.setRemoteFrame(remote);
	view.setLocalFrame(local);
	require(before == stage->grab().toImage(), "Remote and local frames dropped before consent");
	capture("active");
	click("viewVideo");
	require(events.last() == Action::View && !view.canCollapse(), "Explicit viewing");
	view.setRemoteFrame(remote);
	require(before != stage->grab().toImage(), "Remote frame after consent");
	click("callCamera");
	require(events.last() == Action::CameraOn && !visible("callScreen"), "Local camera only");
	view.setLocalFrame(local);
	wait();
	capture("video");
	view.suspendVideo();
	require(events.last() == Action::CameraOff && events[events.size() - 2] == Action::Hide
		&& view.active() && view.canCollapse(), "Minimizing stops camera and viewing only");
	click("viewVideo");
	click("callCamera");
	click("callCamera");
	require(events.last() == Action::CameraOff, "Camera stop");
	click("viewVideo");
	require(events.last() == Action::Hide && view.canCollapse(), "Hide");
	const auto count = events.size();
	click("callScreen");
	require(visible("confirmScreen") && events.size() == count, "Share requires confirmation");
	capture("consent");
	view.suspendVideo();
	require(view.canCollapse() && !visible("confirmScreen") && events.size() == count,
		"Minimizing dismisses pending consent");
	click("callScreen");
	click("cancelScreen");
	require(events.size() == count, "No sharing after cancel");
	click("viewVideo");
	view.setRemoteFrame(remote);
	click("callScreen");
	click("confirmScreen");
	require(events.last() == Action::ScreenOn && events[events.size() - 2] == Action::Hide,
		"Remote video hidden before sharing");
	require(!visible("viewVideo") && !visible("callCamera"), "Sharing privacy");
	view.resize(st::minWidth, st::minHeight);
	wait();
	capture("sharing");
	const auto hint = view.findChild<QLabel*>("callHint");
	call["video_paused"] = true;
	update();
	require(hint && hint->text().contains("paused") && visible("callScreen"), "Paused share can still stop");
	capture("paused");
	call["video_paused"] = false;
	call["video_probing"] = true;
	update();
	require(hint->text().contains("Resuming"), "Video recovery");
	call["video_probing"] = false;
	update();
	require(hint->text().contains("Sharing your screen"), "Restored share");
	view.suspendVideo();
	require(view.active() && call["screen"].toBool() && events.last() == Action::ScreenOn,
		"Authorized presentations continue when minimized");
	click("callScreen");
	require(events.last() == Action::ScreenOff, "Stop share");
	click("viewVideo");
	view.setRemoteFrame(remote);
	call["video_kind"] = "screen";
	call["viewing"] = false;
	update();
	const auto changed = stage->grab().toImage();
	view.setRemoteFrame(remote);
	require(changed == stage->grab().toImage(), "Source switch requires consent again");
	click("endCall");
	require(!view.active(), "Hang up");
	call["state"] = "outgoing";
	call["connecting"] = true;
	call["call_id"] = "demo_3";
	call.remove("route");
	update();
	require(!visible("answerCall") && !visible("callScreen"), "Dialing controls");
	capture("outgoing");
	click("endCall");
	call["call_id"] = "demo_4";
	call["name"] = "Sunday plans";
	call["state"] = "incoming";
	call["connecting"] = false;
	call["route"] = "bluetooth";
	call["host_name"] = "Mei Lin";
	call["conference"] = true;
	call["host"] = false;
	call["video_kind"] = "off";
	update();
	require(hint->text().contains("Mei Lin"), "Host disclosure");
	capture("group-invite");
	call["participants"] = 3;
	click("answerCall");
	require(!visible("callCamera") && !visible("callScreen"), "Guests cannot publish");
	call["video_kind"] = "screen";
	update();
	require(visible("viewVideo"), "Guest opts in to host screen");
	capture("group");
	call["conference_media"] = true;
	call["video_sources"] = QJsonArray{
		QJsonObject{{"id","a"},{"name","Mei Lin"},{"kind","camera"}},
		QJsonObject{{"id","b"},{"name","Sam"},{"kind","camera"}},
		QJsonObject{{"id","c"},{"name","Ana"},{"kind","screen"}},
	};
	call["video_kind"] = "camera";
	call["video_source"] = "a";
	call["video_source_name"] = "Mei Lin";
	call["video_focus"] = "";
	view.focusSource = [&](QString id) {
		require(!call["viewing"].toBool(), "Picker must hide before changing focus");
		call["video_focus"] = id;
		update();
	};
	update();
	require(visible("callCamera") && visible("callScreen"), "Guest publishing controls");
	require(visible("callSources") && visible("viewVideo"), "Guest source selection");
	click("viewVideo");
	view.setRemoteFrame(remote);
	capture("publishers");
	click("callSources");
	const auto menu = view.findChild<QMenu*>("callSourceMenu");
	require(menu && menu->actions().size() == 4 && menu->actions()[0]->isChecked(), "Automatic source");
	require(menu->actions()[2]->text().contains("Sam") && menu->actions()[3]->text().contains("Screen"),
		"Publisher names and kinds");
	menu->actions()[2]->trigger();
	menu->close();
	wait();
	require(events.last() == Action::Hide && call["video_focus"] == "b" && !visible("viewVideo"),
		"Ignore late frames for the old publisher");
	call["video_source"] = "b";
	call["video_source_name"] = "Sam";
	update();
	const auto switched = stage->grab().toImage();
	view.setRemoteFrame(remote);
	require(switched == stage->grab().toImage(), "New publisher needs consent");
	click("viewVideo");
	view.setRemoteFrame(remote);
	require(switched != stage->grab().toImage(), "Viewing the selected publisher");
	call["video_focus"] = "";
	call["video_source"] = "a";
	call["video_source_name"] = "Mei Lin";
	update();
	const auto autoChanged = stage->grab().toImage();
	view.setRemoteFrame(remote);
	require(autoChanged == stage->grab().toImage(), "Automatic switch must discard late camera frames");
	call["viewing"] = false;
	call["reconnecting"] = true;
	call["continuing"] = true;
	update();
	const auto status = view.findChild<QLabel*>("callStatus");
	require(status && status->text().contains("Reconnecting") && !visible("viewVideo")
		&& !visible("callSources") && !visible("callCamera"), "Reconnection blocks video");
	call["reconnecting"] = false;
	update();
	require(status->text().contains("Call continues") && visible("viewVideo"), "Call handoff");
	capture("continued");
	view.resize(st::windowWidth, st::windowHeight);
	call["video_gallery"] = true;
	call["participants"] = 5;
	call["route"] = "lan";
	auto sources = QJsonArray{
		QJsonObject{{"id","a"},{"name","Mei Lin"},{"kind","camera"}},
		QJsonObject{{"id","b"},{"name","Sam"},{"kind","camera"}},
		QJsonObject{{"id","c"},{"name","Ana"},{"kind","camera"}},
		QJsonObject{{"id","d"},{"name","Hugo"},{"kind","camera"}},
	};
	call["video_sources"] = sources;
	view.focusSource = [&](QString id) {
		require(call["viewing"].toBool(), "Pin preserves group consent");
		call["video_grid"] = id == "!grid";
		if (id == "!grid") id.clear();
		call["video_focus"] = id;
		if (id == "b") {
			update();
			const auto preview = stage->grab().toImage();
			require(preview.pixelColor(preview.width()/3,preview.height()/2) == QColor(0x834F81),
				"Pin shows the tapped tile during switch");
		}
		if (!id.isEmpty()) for (const auto value : sources) {
			const auto item = value.toObject();
			if (item["id"] == id) {
				call["video_source"] = id;
				call["video_source_name"] = item["name"];
				call["video_kind"] = item["kind"];
			}
		}
		update();
	};
	update();
	require(!visible("galleryTile_b"), "No video before consent");
	click("viewVideo");
	view.setRemoteFrame(remote);
	view.setTileFrame("b",local);
	view.setTileFrame("c",frame(QColor(0x345999)));
	view.setTileFrame("d",frame(QColor(0x407862)));
	require(visible("galleryTile_a") && visible("galleryTile_d"), "Four videos");
	const auto all = stage->grab().toImage();
	view.setTileFrame("fake",local);
	require(all == stage->grab().toImage(), "Unknown tiles ignored");
	capture("gallery");
	click("hideCallControls");
	require(!visible("endCall") && visible("galleryTile_b"), "Gallery remains interactive");
	click("galleryTile_b");
	require(!visible("endCall") && call["video_focus"] == "b", "Pin without restoring controls");
	view.showControls();
	wait();
	view.setRemoteFrame(local);
	require(!visible("galleryTile_a") && visible("callGrid") && call["video_focus"] == "b",
		"Pin expands a single feed");
	capture("focus");
	sources[2] = QJsonObject{{"id","c"},{"name","Ana"},{"kind","screen"}};
	call["video_sources"] = sources;
	update();
	require(!visible("galleryTile_c") && call["video_focus"] == "b", "Pin wins over screen");
	click("callGrid");
	require(visible("galleryTile_c"), "Forced grid with a sole screen");
	click("callGrid");
	call["video_source"] = "c";
	call["video_kind"] = "screen";
	call["video_source_name"] = "Ana";
	update();
	view.setRemoteFrame(remote);
	require(!visible("galleryTile_c") && visible("callGrid") && call["viewing"].toBool(), "Auto screen");
	sources[3] = QJsonObject{{"id","d"},{"name","Hugo"},{"kind","screen"}};
	call["video_sources"] = sources;
	update();
	require(visible("galleryTile_c") && visible("galleryTile_d"), "Two shared screens return to grid");
	click("viewVideo");
	view.setTileFrame("d",remote);
	require(!visible("galleryTile_d") && !call["viewing"].toBool(), "Hide whole gallery");
	call["host"] = true;
	call["continuing"] = false;
	update();
	require(view.findChild<QAbstractButton*>("endCall")->text() == "Leave", "Creator can leave");
	click("endCall");
}
