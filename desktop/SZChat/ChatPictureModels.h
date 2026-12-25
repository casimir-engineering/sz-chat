#pragma once

#include "ChatModels.h"

#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QSet>
#include <QtGui/QImage>

class QNetworkAccessManager;

namespace ChatUi {

// What one request cost, short.
[[nodiscard]] QString dollars(double value);

struct MadePicture {
	QImage image;
	QString cost;
	QString problem; // In the words the person reads. There is no picture then.
	bool key = false; // Another key would help.
};

// The models that make a picture from a description, at companies that keep nothing. Kept until the app closes.
class PictureModels final : public QObject {
	Q_OBJECT

public:
	using QObject::QObject;

	void load();
	[[nodiscard]] bool loading() const { return _loading; }
	[[nodiscard]] const QList<Model> &list() const { return _list; }
	// What the person chose last on this computer, for pictures only.
	[[nodiscard]] QString chosen() const;
	static void choose(const QString &id);

	// One request, never repeated. Deleting what this returns ends it.
	QPointer<QObject> make(const QString &key, const QString &model, const QString &words, std::function<void(MadePicture)> done);

signals:
	void changed();

private:
	void ask(const QString &path, std::function<void(QJsonObject)> done);
	void price();
	[[nodiscard]] QString size(const QString &model) const;
	[[nodiscard]] QJsonObject request(const QString &model, const QString &words) const;

	QNetworkAccessManager *_network = nullptr;
	QList<Model> _list;
	QHash<QString, QJsonObject> _abilities;
	QStringList _unpriced;
	int _asking = 0;
	bool _loading = false;

};

}
