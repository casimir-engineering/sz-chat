#pragma once

#include "ChatAgentRun.h"

#include <QtCore/QByteArray>
#include <QtCore/QList>

class QNetworkAccessManager;

// Pages from the public web for the Assistant. Only https, only public addresses, no cookies, no scripts, nothing kept,
// and nothing in a request about the person or the computer. What comes back was written by strangers.
namespace ChatAgent {

struct WebLink {
	QString label, address;
	QString text; // What a search says about it.
};

struct WebPage {
	QString address, title, text;
	QList<WebLink> links;
	QList<WebLink> pictures = {};
};

class Web final {
public:
	explicit Web(QObject *parent);

	// As it may be opened, or nothing.
	[[nodiscard]] static QString address(const QString &raw);

	// Both throw a Refusal that says why it didn’t work.
	Task<WebPage> page(RunPtr run, QString address);
	Task<QList<WebLink>> search(RunPtr run, QString words);

private:
	struct Answer {
		QString address, type;
		QByteArray bytes;
	};
	// `home`: the site it has to stay on, also when it is sent elsewhere.
	Task<Answer> get(RunPtr run, QString address, int patience, QString home = {});

	QNetworkAccessManager *_network = nullptr;
	bool _second = false; // The first search site gave no answer, so the other one is asked first.

};

}
