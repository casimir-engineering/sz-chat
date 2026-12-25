#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QElapsedTimer>
#include <QtCore/QEventLoop>
#include <QtCore/QFile>
#include <QtCore/QUrl>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>

#include <functional>
#include <map>
#include <optional>
#include <vector>

// Fetches the package of an update from GitHub and both mirrors at once, in pieces. Whoever has finished a piece gets the
// next one, so a slow source holds up nobody. The counterpart of MacUpdatePieces.swift, and Android has the same rules.
// Nothing here is trusted: the whole file is checked against the signed manifest afterwards.
class WinUpdatePieces final {
public:
	enum class Result {
		Whole, // Every piece is there.
		Unusable, // No source gives parts of the file. The way with one source at a time may still work.
		Unavailable, // Stopped or cut off. What has arrived stays for the next time.
		Storage,
	};
	struct Place {
		QUrl url;
		bool mirror = false;
	};
	// Where a redirect goes, empty if it may not be followed. The last one keeps it within one release.
	using Follow = std::function<QUrl(const QUrl &from, const QByteArray &location, QUrl *pin)>;

	// The file and, beside it, the list of how much of each piece has arrived.
	WinUpdatePieces(QNetworkAccessManager *network, const QString &file, const QString &list, qint64 size);
	~WinUpdatePieces();

	Result run(const QList<Place> &places, Follow follow, std::function<bool()> stopped, std::function<void(int)> progress);

private:
	struct Source {
		Place place;
		QUrl found; // Where GitHub's redirects ended.
		int busy = 0;
		int most = 1;
		std::optional<double> rate;
		int failures = 0;
		int lastFailure = -1;
		qint64 rest = 0;
		bool dropped = false;
	};
	struct Request {
		int source = 0;
		int piece = 0;
		qint64 at = 0; // Where the next byte goes.
		qint64 start = 0;
		qint64 end = 0;
		QUrl url;
		QUrl pin;
		int hop = 0;
		bool mirror = false;
		bool shortcut = false; // Asked at the address found before.
		bool good = false;
		qint64 began = 0;
		qint64 bytes = 0;
		QNetworkReply *reply = nullptr;
	};
	enum class End { Done, Broken, Missing, Wrong, Overtaken };

	bool open();
	qint64 left(int piece) const;
	qint64 total() const;
	std::optional<int> next(int source) const;
	void step();
	void ask(int id);
	void take(int id);
	void answered(int id);
	void end(int id, End how);
	void drop(Request &request);
	void finish(Result result);

	QNetworkAccessManager *_network = nullptr;
	QFile _file;
	QFile _list;
	const qint64 _size;
	std::vector<qint64> _arrived;
	std::vector<Source> _sources;
	std::map<int, Request> _requests;
	Follow _follow;
	std::function<void(int)> _progress;
	QEventLoop _loop;
	QElapsedTimer _clock;
	std::optional<Result> _result;
	qint64 _before = 0;
	int _number = 0;
	int _shown = 0;
	bool _refused = false;

};
