#pragma once

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QString>
#include <QtNetwork/QNetworkRequest>

#include <functional>

namespace ChatUi {

// The library’s rule for a model’s name, such as openai/gpt-4.1-mini.
[[nodiscard]] bool modelName(const QString &text);

struct Model {
	QString id, name, maker, cost;
	qint64 created = 0; // Seconds. When OpenRouter first had it.
	[[nodiscard]] QString detail() const;
};
// The newest first. What a model costs is the caller’s business.
[[nodiscard]] QList<Model> readModels(const QJsonArray &entries, const std::function<QString(const QJsonObject &)> &cost);

// Goes to this address alone, and leaves nothing behind on this computer.
[[nodiscard]] QNetworkRequest plainRequest(const QString &address);

}
