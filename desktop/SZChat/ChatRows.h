#pragma once

#include "ChatFind.h"
#include "ChatStyle.h"

#include <QtWidgets/QLayout>

// What the chat list and the page Add friends share.
namespace ChatUi {

inline bool incoming(const QJsonObject &row) {
	const auto direction = str(row, "request_direction");
	return !flag(row, "blocked") && (direction == u"incoming"
		|| (direction != u"outgoing" && str(obj(row, "waiting"), "kind") == u"request"));
}

inline bool pending(const QJsonObject &row) {
	return incoming(row) || str(row, "request_direction") == u"outgoing";
}

// Nothing about the person is open. A file from them that waits to be accepted changes nothing between the two.
inline bool settled(const QJsonObject &row) {
	const auto kind = str(obj(row, "waiting"), "kind");
	return kind.isEmpty() || kind == u"offer";
}

// A friend who can be invited to a group.
inline bool eligible(const QJsonObject &row) {
	const auto key = str(row, "conversation_id");
	return !key.isEmpty() && key != u"you" && !flag(row, "blocked")
		&& !str(row, "drop_label").isEmpty()
		// A file that waits to be accepted keeps nobody out.
		&& settled(row);
}

inline bool matches(const QJsonObject &row, const QString &query) {
	return query.isEmpty() || ListSearch::matches(str(row, "title"), query)
		|| str(row, "subtitle").contains(query, Qt::CaseInsensitive);
}

inline QLabel *heading(const QString &text) {
	const auto result = label(text, u"section"_q, true);
	result->setContentsMargins(st::inset, st::inset, st::inset, st::gap);
	return result;
}

}
