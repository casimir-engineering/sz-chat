#pragma once

#include <QtCore/QJsonObject>

#include <functional>

class QWidget;

namespace ChatUi {

// Something shared from a linked app, drawn in its message. Everything in it was written by someone else.
QWidget *sharedCard(const QJsonObject &item, int width, std::function<void(QString)> action);

}
