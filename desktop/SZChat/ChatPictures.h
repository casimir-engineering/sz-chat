#pragma once

#include "ChatPictureModels.h"
#include "ChatStyle.h"

#include <QtWidgets/QDialog>

class QPlainTextEdit;
class QStackedWidget;

namespace ChatUi {

// Where a folder or a group gets another picture.
struct PictureChange {
	QString name;
	bool own = false; // It has a picture that can be removed.
	std::function<Avatar*(int size)> face; // As it is now.
	std::function<void(QJsonObject picture, std::function<void(bool)> done)> set;
	std::function<QString()> key;
	std::function<void(QDialog *over, std::function<void(QString)> done)> askKey;
	std::function<void(QDialog *over, QString now, std::function<void(QString)> done)> chooseModel;
	PictureModels *models = nullptr;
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
	void choosePhoto();
	void pick(int icon);
	void use(const QImage &picture);
	void save(const QJsonObject &picture);
	void make(const QString &key = {});
	void showMaking();
	void showModel();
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
	QLabel *_state = nullptr, *_problem = nullptr, *_model = nullptr, *_detail = nullptr;
	QPlainTextEdit *_words = nullptr;
	QPushButton *_back = nullptr, *_other = nullptr, *_newKey = nullptr, *_stop = nullptr, *_make = nullptr, *_take = nullptr;
	QPointer<QObject> _job;
	MadePicture _made;
	bool _stopped = false;

};

}
