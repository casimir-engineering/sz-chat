#pragma once

#include "ChatStyle.h"

#include <QtWidgets/QLayout>

// What the chat list and the page Add friends share.
namespace ChatUi {

inline bool incoming(const QJsonObject &row) {
	return !flag(row, "blocked") && (str(row, "request_direction") == u"incoming"
		|| str(obj(row, "waiting"), "kind") == u"request");
}

inline bool pending(const QJsonObject &row) {
	return incoming(row) || str(row, "request_direction") == u"outgoing";
}

inline bool matches(const QJsonObject &row, const QString &query) {
	return query.isEmpty() || str(row, "title").contains(query, Qt::CaseInsensitive)
		|| str(row, "subtitle").contains(query, Qt::CaseInsensitive);
}

inline QLabel *heading(const QString &text) {
	const auto result = label(text, u"section"_q, true);
	result->setContentsMargins(st::inset, st::inset, st::inset, st::gap);
	return result;
}

}
