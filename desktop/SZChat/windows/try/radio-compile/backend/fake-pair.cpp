#include "CentralPair.h"

#include <QtCore/QList>
#include <QtCore/QtLogging>

namespace {
void check(bool value, const char *reason) {
	if (!value) qFatal("%s", reason);
}
}

int main() {
	const auto announcement = QByteArray(48, 'a');
	const auto message = QByteArray(98, 'm');
	int limit = 100;
	QList<QByteArray> writes;
	QList<ChatBitchat::Sent> complete;
	QList<bool> handoffs;
	const auto fits = [&](qsizetype size) { return size <= limit; };
	const auto write = [&](QByteArray bytes, ChatBitchat::Sent sent) {
		writes.push_back(std::move(bytes));
		complete.push_back(std::move(sent));
	};
	const auto done = [&](bool accepted) { handoffs.push_back(accepted); };
	const auto pair = [&] { WinBitchat::OfferCentralPair(announcement, message, fits, write, done); };

	limit = 90;
	pair();
	check(writes.isEmpty() && handoffs == QList<bool>{false}, "fit both before any write");

	limit = 100;
	pair();
	check(writes == QList<QByteArray>{announcement}, "announcement must go first");
	auto result = complete[0];
	result(true);
	result(true);
	check(writes == (QList<QByteArray>{announcement, message}) && handoffs.size() == 1,
		"message handoff must follow the announcement exactly once");
	result = complete[1];
	result(true);
	result(false);
	check(handoffs == (QList<bool>{false, true}), "duplicate result changed acceptance");

	pair();
	limit = 90;
	result = complete[2];
	result(true);
	check(writes.size() == 3 && handoffs == (QList<bool>{false, true, false}),
		"link capacity must be rechecked before sending the message");

	limit = 100;
	pair();
	result = complete[3];
	result(false);
	check(writes.size() == 4 && handoffs == (QList<bool>{false, true, false, false}),
		"losing the first handoff must preserve the draft");
	return 0;
}
