#pragma once

#include <QtCore/QObject>
#include <QtCore/QJsonObject>
#include <QtGui/QImage>

#include <functional>
#include <memory>

class ChatMedia final : public QObject {
	Q_OBJECT
public:
	explicit ChatMedia(QObject *parent = nullptr);
	~ChatMedia() override;

	static bool supported();
	static void requestMicrophone(QObject *context, std::function<void(bool)> done);
	void startAudio();
	void setMuted(bool muted);
	void stop();
	QJsonObject poll();
	void receive(const QJsonObject &response);
	void setVideo(QString kind);
	void setViewing(bool viewing);

Q_SIGNALS:
	void tileFrame(QString id, QImage image);
	void audioReady();
	void audioFailed(QString reason);
	void videoFailed(QString reason);
	void viewingFailed(QString reason);
	void frame(QImage image, QString kind, bool local);
	void sharingChanged(QString kind);

private:
	struct State;
	std::unique_ptr<State> _state;
};
