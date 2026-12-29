#pragma once

#include <QtCore/QString>

// Where a setting is.
enum class SettingsPlace { Settings, Background, Profile, Alerts, Privacy, Translation, Languages, Files, Devices, Apps, Folders, Agent, Access, Notices };

// What the search of the settings can find.
struct SettingsEntry {
	SettingsPlace place = SettingsPlace::Settings;
	QString title, path, words;
	QString at; // The name of its widget there. “=”: the one with this title. Empty: the page itself.

	bool operator==(const SettingsEntry&) const = default;
};
