#pragma once

#include "ChatComing.h"
#include "ChatStyle.h"
#include "ChatVoice.h"

#include <QtCore/QTimer>

namespace ChatUi {

[[nodiscard]] QString voiceTime(double seconds);
// By this name every app knows a voice message.
[[nodiscard]] bool voiceName(const QString &name);

// What is playing, or was paused. One recording at a time in the whole app.
class VoicePlayer final : public QObject {
	Q_OBJECT

public:
	[[nodiscard]] static VoicePlayer &get();

	// Starts, pauses or goes on. Plays only from one place to the other, in seconds.
	bool toggle(const QString &path, double from = 0, double to = 0, bool normalSpeed = false);
	void pause();
	void stop();
	void seek(double seconds);
	void nextSpeed();
	[[nodiscard]] bool playing() const;
	[[nodiscard]] double time() const;
	[[nodiscard]] double speed() const { return _speed; }
	[[nodiscard]] bool has(const QString &path) const { return !path.isEmpty() && _path == path; }

Q_SIGNALS:
	void changed();

private:
	VoicePlayer();

	QTimer _tick;
	QString _path;
	double _from = 0, _to = 0, _speed = 1;

};

// The recording that waits to be sent: play it, and cut it at both ends.
class VoiceStrip final : public QWidget {
	Q_OBJECT

public:
	VoiceStrip();

	void load(const QString &path, const ChatVoice::Shape &shape);
	[[nodiscard]] QString path() const { return _path; }
	[[nodiscard]] double from() const { return _from; }
	[[nodiscard]] double to() const { return _to; }
	[[nodiscard]] double length() const { return (_to - _from) * _shape.length; }
	void listen();

protected:
	void paintEvent(QPaintEvent *) override;
	void mousePressEvent(QMouseEvent *event) override;
	void mouseMoveEvent(QMouseEvent *event) override;
	void mouseReleaseEvent(QMouseEvent *event) override;
	void keyPressEvent(QKeyEvent *event) override;

private:
	[[nodiscard]] QRectF track() const;
	[[nodiscard]] int grip(QPointF at) const; // 1 the beginning, 2 the end.
	void move(int which, double place);

	QString _path;
	ChatVoice::Shape _shape;
	double _from = 0, _to = 1;
	int _held = 0;

};

// The loudness of the last seconds while recording.
class VoiceMeter final : public QWidget {
public:
	VoiceMeter();
	void add(double level);
	void clear();

protected:
	void paintEvent(QPaintEvent *) override;

private:
	QList<float> _levels;

};

// A voice message in the chat. Without a path it isn’t on this computer yet.
[[nodiscard]] QWidget *voiceMessage(const QString &path, double seconds, bool mine,
	const Place &place = {}, std::function<void(QJsonObject)> ask = nullptr);

}
