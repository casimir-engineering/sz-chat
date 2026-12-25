#pragma once

#include "ChatFindPicture.h"
#include "ChatPictureModels.h"
#include "ChatStyle.h"

#include <QtWidgets/QDialog>

class QPlainTextEdit;
class QScrollArea;
class QStackedWidget;

namespace ChatUi {

// The app’s own pictures, by their English names, and one of them on a color of kPictureColors.
[[nodiscard]] QStringList pictureIcons();
[[nodiscard]] QImage iconPicture(int icon, int color);
// As the library takes it: square, small and with nothing in it but the picture.
[[nodiscard]] QJsonObject pictureField(const QImage &picture);

// Where a folder, a group or the person gets another picture.
struct PictureChange {
	QString name;
	bool group = false; // Else a folder.
	bool person = false; // The person’s own picture: a photo or an animal.
	int animal = -1; // Which one it is now.
	bool own = false; // It has a picture that can be removed.
	std::function<Avatar*(int size)> face; // As it is now.
	std::function<void(QJsonObject picture, std::function<void(bool)> done)> set;
	std::function<QString()> key;
	std::function<void(QDialog *over, std::function<void(QString)> done)> askKey;
	std::function<void(QDialog *over, QString now, std::function<void(QString)> done)> chooseModel;
	// Which model looks at pictures. It is asked again after `loadEyes`.
	std::function<PictureEyes()> eyes;
	std::function<void(std::function<void()> done)> loadEyes;
	PictureModels *models = nullptr;
};

// The picture chosen for a folder or a group that still gets its name.
struct NextPicture {
	QJsonObject field; // As the library takes it. Empty: none.
	std::function<void()> changed;
	std::function<void(Avatar*)> plain; // What it looks like without one.

	void show(Avatar *view) const {
		if (plain) plain(view);
		view->setPicture(QImage::fromData(QByteArray::fromBase64(field[u"data_base64"].toString().toLatin1())));
	}
};

// Nothing changes before the person chooses to use what they see.
class PictureDialog final : public QDialog {
public:
	PictureDialog(QWidget *parent, PictureChange change, const Colors &c);
	~PictureDialog();
	void reject() override;

private:
	class Preview;
	QWidget *buildFirst();
	QWidget *buildMaking();
	QWidget *buildAnimals();
	void choosePhoto();
	void pick(int icon);
	void use(const QImage &picture);
	void save(const QJsonObject &picture);
	void withKey(std::function<void(QString)> go, bool another = false);
	void make(const QString &key);
	void find(const QString &key);
	void showMaking();
	void showModel();
	void showFound();
	[[nodiscard]] QString words() const;

	PictureChange _change;
	Colors _c;
	QStackedWidget *_pages = nullptr;
	Avatar *_face = nullptr, *_next = nullptr;
	QPushButton *_use = nullptr;
	QList<QPushButton*> _choices;
	QList<QLabel*> _failed;
	QImage _photo;
	int _icon = -1, _color = 0;
	bool _saving = false;

	Preview *_preview = nullptr;
	Avatar *_small = nullptr;
	QScrollArea *_view = nullptr;
	QLabel *_state = nullptr, *_cost = nullptr, *_problem = nullptr, *_told = nullptr, *_model = nullptr, *_detail = nullptr;
	QPlainTextEdit *_words = nullptr;
	QPushButton *_back = nullptr, *_other = nullptr, *_newKey = nullptr, *_stop = nullptr;
	QPushButton *_find = nullptr, *_make = nullptr, *_take = nullptr;
	QPointer<QObject> _job;
	MadePicture _made;
	bool _stopped = false;
	PictureFinder *_finder = nullptr;
	bool _found = false; // The picture on show was found, not made.

};

}
