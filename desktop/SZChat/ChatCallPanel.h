#pragma once

#include "ChatStyle.h"
#include <QtCore/QElapsedTimer>
#include <QtCore/QTimer>
#include <QtGui/QImage>
#include <functional>

class QCheckBox;
class QHBoxLayout;

class ChatCallPanel final : public QWidget {
public:
	enum class Action {
		Answer,
		End,
		Mute,
		Unmute,
		CameraOn,
		CameraOff,
		ScreenOn,
		ScreenOff,
		View,
		Hide,
		Chats,
	};

	explicit ChatCallPanel(QWidget *parent = nullptr);
	std::function<void(Action)> perform;
	std::function<void(QString)> focusSource;
	std::function<void(bool)> setTextPriority;
	void showControls();
	void setCall(const QJsonObject &state, const QJsonObject &avatar = {});
	void suspendVideo();
	void setLocalFrame(const QImage &frame);
	void setTileFrame(const QString &id, const QImage &frame);
	void setRemoteFrame(const QImage &frame);
	void setError(const QString &text);
	void addTool(QWidget *tool);
	bool active() const;
	bool canCollapse() const;
	QString peer() const;
	QString duration() const;

protected:
	void paintEvent(QPaintEvent *) override;

private:
	class Stage;
	class Button;
	void setControlsHidden(bool hidden);
	void updateButtons();
	void updateTime();
	void chooseSource();
	void request(Action action);
	Stage *_stage;
	QWidget *_header;
	QWidget *_footer;
	QHBoxLayout *_tools;
	QPushButton *_hideControls;
	QCheckBox *_textPriority;
	bool _controlsHidden = false;
	QLabel *_peer;
	QLabel *_route;
	QLabel *_status;
	QLabel *_hint;
	QLabel *_error;
	QPushButton *_chats;
	QPushButton *_view;
	QPushButton *_sources;
	QPushButton *_grid;
	QWidget *_confirm;
	Button *_answer;
	Button *_end;
	Button *_mute;
	Button *_camera;
	Button *_screen;
	QTimer _clock;
	QTimer _dismiss;
	QTimer _warnDelay;
	bool _atRisk = false;
	QElapsedTimer _elapsed;
	QJsonObject _call;
	bool _wantView = false;
	bool _confirmScreen = false;

};
