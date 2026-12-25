#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>

// An update that brings only what changed. The installed app is written into one file, the same bytes for the same contents
// (updates/deltas.py does it when a version is released), and the difference turns that file into the one of the new app.
struct UpdateDifference {
	QString file;
	QByteArray from; // SHA-256 of the installed app in that form.
	qint64 size = 0; // The new app in that form, by the signed manifest.
	QByteArray sha256;
};

// Leaves the new app in "result", a folder that isn't there yet. "work" is a folder for two large files, which are gone
// afterwards. False when anything at all is not as it should be: then there is no result, and the whole package is needed.
bool ApplyUpdateDifference(const QString &app, const UpdateDifference &difference, const QString &result, const QString &work);
