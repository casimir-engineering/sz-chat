#pragma once

#include "ChatFindPictureWeb.h"

#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QPointer>
#include <QtCore/QRectF>
#include <QtCore/QSet>
#include <QtCore/QStringList>

#include <functional>
#include <optional>

class QNetworkAccessManager;

namespace ChatUi {

// The model that looks at pictures, and about what one search with it costs. No price: not known.
struct PictureEyes {
	QString id, name, price;
};
// The Assistant’s own model if it can see pictures, else the cheapest of those that are good at it. `entries` is OpenRouter’s list.
[[nodiscard]] PictureEyes pictureEyes(const QJsonArray &entries, const QString &assistant);

// Looks for a picture in the person’s place: searches, looks at what there is, picks what fits and finishes it.
// The person sees one picture at a time.
class PictureFinder final : public QObject {
public:
	struct Use {
		bool group = false; // Else a folder.
		QString name;
		bool dark = false; // The page it is shown on.
	};
	PictureFinder(QObject *parent, Use use, std::function<void()> changed);

	void start(const QString &words, const QString &key, const PictureEyes &eyes);
	void stop();
	// The other way is tried now.
	void quiet();

	[[nodiscard]] bool busy() const { return !_job.isNull(); }
	[[nodiscard]] bool stopped() const { return _stopped; }
	[[nodiscard]] const QImage &picture() const { return _picture; }
	[[nodiscard]] const QString &site() const { return _site; }
	[[nodiscard]] const QString &problem() const { return _problem; } // In the words the person reads.
	[[nodiscard]] bool keyRefused() const { return _keyRefused; }
	// What the last search cost, also one that found nothing.
	[[nodiscard]] const QString &cost() const { return _cost; }
	// Whether these words were looked for already, so that the next picture is another one.
	[[nodiscard]] bool same(const QString &words) const;

private:
	// One of a dozen, as the model saw it.
	struct Candidate {
		FoundPicture found;
		QImage preview;
	};
	struct Choice {
		Candidate of;
		QRectF subject;
		std::optional<QRgb> ground;
		bool symbol = false;
	};

	void look();
	void load(QList<FoundPicture> found);
	void choose(const QList<QImage> &previews, const QList<FoundPicture> &found);
	void finish();
	void take(const Choice &choice, const QImage &image);
	void nothing();
	void end(const QString &problem, bool key = false);
	void ask(const QString &name, const QString &task, const QJsonValue &content, const QJsonObject &form,
		std::function<void(QJsonObject)> done);
	[[nodiscard]] QString wanted() const;

	const Use _use;
	const std::function<void()> _changed;
	QNetworkAccessManager *_network = nullptr;
	QPointer<QObject> _job; // Deleting it ends everything that is under way.
	QString _words, _key;
	PictureEyes _eyes;
	bool _another = false;
	int _looks = 0; // Searches since the last click.

	QImage _picture;
	QString _site, _asked, _problem, _cost;
	QString _full; // Where the picture on show came from.
	size_t _mark = 0;
	bool _keyRefused = false, _stopped = false;
	double _spent = 0.;
	// All of this belongs to one description.
	QString _searched;
	QStringList _used; // Words of the searches.
	QSet<QString> _seen;
	QSet<size_t> _marks;
	QList<Choice> _next; // Also fit, and weren’t shown yet.

};

}
