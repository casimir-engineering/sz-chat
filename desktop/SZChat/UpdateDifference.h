#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>

// An update that brings only what changed. The installed app is written into one file, the same bytes for the same contents
// (updates/deltas.py does it when a version is released). The difference turns that file into the one of the new app, on
// Windows into its installer.
struct UpdateDifference {
	QString file;
	QByteArray from; // SHA-256 of the installed app in that form.
	qint64 size = 0; // What it leads to, by the signed manifest.
	QByteArray sha256;
};

// Makes the file it leads to, checked. "work" is a folder for a large file, which is gone afterwards. False when anything at
// all is not as it should be: then there is no result, and the whole package is needed.
bool RebuildUpdate(const QString &app, const UpdateDifference &difference, const QString &result, const QString &work);

// The same for an app that is a folder. Leaves the new one in "result", which isn't there yet.
bool ApplyUpdateDifference(const QString &app, const UpdateDifference &difference, const QString &result, const QString &work);
