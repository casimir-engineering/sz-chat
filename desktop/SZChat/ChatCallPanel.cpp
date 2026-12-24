#include "ChatCallPanel.h"

#include "ChatFind.h"
#include "ChatItems.h"
#include "ChatGallery.h"
#include "ChatGalleryTile.h"
#include "TelegramUi.h"

#include <QtCore/QJsonArray>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtWidgets/QCheckBox>
#include <QtGui/QPainter>
#include <QtGui/QPainterPath>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QMenu>

#ifdef Q_OS_MACOS
#include <os/log.h>
#endif

using namespace ChatUi;

namespace {

QString directRoute(const QJsonObject &call) {
	const auto method = str(call, "route");
	if (method == u"lan") return QObject::tr("Local network");
	if (method == u"p2p_wifi") return QObject::tr("Wi-Fi Direct");
	if (method == u"bluetooth") return QObject::tr("Bluetooth");
	if (method == u"internet") return QObject::tr("Internet");
	return {};
}

bool sourceOffered(const QJsonObject &call) {
	const auto kind = str(call, "video_kind");
	if ((kind != u"camera" && kind != u"screen") || flag(call, "reconnecting")) return false;
	const auto id = str(call, "video_source");
	if (!flag(call, "conference_media")) return id.isEmpty();
	const auto focus = str(call, "video_focus");
	if (id.isEmpty() || (!focus.isEmpty() && id != focus)) return false;
	for (const auto value : call[u"video_sources"].toArray()) {
		if (value[u"id"].toString() == id && value[u"kind"].toString() == kind) return true;
	}
	return false;
}

QString sourceLabel(const QString &name, const QString &kind) {
	const auto label = kind == u"screen" ? QObject::tr("Screen") : QObject::tr("Camera");
	return name.isEmpty() ? label : name.simplified() + u" · "_q + label;
}

QLabel *centered(const QString &name, const QString &style) {
	const auto result = label({});
	result->setObjectName(name);
	result->setAlignment(Qt::AlignCenter);
	result->setStyleSheet(style);
	return result;
}

}

class ChatCallPanel::Button final : public QAbstractButton {
public:
	explicit Button(QString name) {
		ChatHide::plain(this);
		setObjectName(name);
		setFixedSize(st::callButton, st::callCircle + st::button);
		setFocusPolicy(Qt::StrongFocus);
		setCursor(Qt::PointingHandCursor);
	}

	void showAction(QString text, QString icon, QColor color, bool active = false) {
		setText(text);
		setAccessibleName(text);
		_icon = TelegramUi::icon(icon, active ? QColor(0x142A42) : QColor(Qt::white));
		_color = active ? QColor(Qt::white) : color;
		update();
	}

protected:
	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		if (!isEnabled()) p.setOpacity(.48);
		const auto size = st::callCircle;
		const auto circle = QRect((width() - size) / 2, st::unit, size, size);
		if (hasFocus()) {
			p.setPen(QPen(Qt::white, st::line));
			p.drawEllipse(circle.marginsAdded(QMargins(st::unit, st::unit, st::unit, st::unit)));
		}
		p.setPen(Qt::NoPen);
		p.setBrush(isDown() ? _color.darker(118)
			: underMouse() ? _color.lighter(116) : _color);
		p.drawEllipse(circle);
		const auto radius = st::callIcon / 2;
		const auto center = circle.center();
		_icon.paint(&p, center.x() - radius, center.y() - radius, st::callIcon, st::callIcon);
		p.setPen(Qt::white);
		p.setFont(ChatUi::font(st::small, true));
		p.drawText(QRect(0, size + st::gap, width(), st::margin), Qt::AlignCenter, text());
	}

	void enterEvent(QEnterEvent *e) override {
		QAbstractButton::enterEvent(e);
		update();
	}

	void leaveEvent(QEvent *e) override {
		QAbstractButton::leaveEvent(e);
		update();
	}

private:
	QColor _color;
	QIcon _icon;

};

class ChatCallPanel::Stage final : public QWidget {
public:
	Stage() {
		_face.setParent(this);
		_expire.setSingleShot(true);
		connect(&_expire, &QTimer::timeout, this, [this] {
			_remote = {};
			_pendingPaint = false;
			update();
		});
		setObjectName(u"callStage"_q);
		setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
	}

	void configure(QString name, const QJsonObject &data, bool remote, bool local) {
		if (_name != name || _avatar != data) {
			_name = name;
			_avatar = data;
			_face.setPerson(data, name);
		}
		_watching = remote;
		placeAvatar();
		if (!remote) {
			_remote = {};
			_pendingPaint = false;
		}
		if (!local) _local = {};
		update();
	}

	void resetVideoCounts() {
#ifdef Q_OS_MACOS
		_cameraCounts = _screenCounts = {};
#endif
	}

	std::function<void(QString)> pin;
	std::function<void()> restore;
	bool immersive = false;

	void gallery(const QJsonObject &call) {
		auto current = str(call, "video_source");
		auto name = str(call, "video_source_name");
		auto kind = str(call, "video_kind");
		// Preserve the selected tile during the direct round trip for a
		// higher quality key frame. Never substitute another speaker.
		const auto pinnedId = str(call, "video_focus");
		if (_watching && ChatGallery::supported(call) && !pinnedId.isEmpty() && pinnedId != current) {
			for (const auto value : call[u"video_sources"].toArray()) {
				const auto item = value.toObject();
				if (str(item, "id") != pinnedId) continue;
				current = pinnedId;
				name = str(item, "name");
				kind = str(item, "kind");
				break;
			}
		}
		if (current != _primary || kind != _kind || name != _publisher) {
			_remote = {};
			_pendingPaint = false;
			_expire.stop();
			if (_watching && ChatGallery::supported(call) && !ChatGallery::tiled(call)) {
				for (auto tile : _tiles) {
					if (tile->id() != current) continue;
					_remote = tile->preview(name, kind);
					if (!_remote.isNull()) _expire.start(1200);
				}
			}
			_primary = current;
			_kind = kind;
			_publisher = name;
		}
		auto entries = QList<QJsonObject>();
		if (_watching && ChatGallery::tiled(call) && sourceOffered(call)) {
			auto extra = 0;
			for (const auto value : call[u"video_sources"].toArray()) {
				auto item = value.toObject();
				if (str(item, "id") != current && ++extra > 3) continue;
				entries.append(item);
			}
			if (flag(call, "camera")) entries.append({{"id","!self"},{"name",tr("You")},{"kind","camera"}});
		}
		while (_tiles.size() > entries.size()) {
			auto tile = _tiles.takeLast();
			tile->showFrame({});
			tile->hide();
			tile->setObjectName({});
			tile->deleteLater();
		}
		for (auto i = 0; i < entries.size(); ++i) {
			const auto fresh = _tiles.size() == i;
			if (fresh) {
				auto tile = new ChatGalleryTile(this);
				tile->painted = [this](bool screen) { countFrame(screen, true); };
				connect(tile, &QAbstractButton::clicked, this, [this, tile] {
					if (_watching && pin && tile->isVisible() && tile->id() != u"!self") pin(tile->id());
				});
				_tiles.append(tile);
			}
			auto tile = _tiles[i];
			tile->configure(entries[i]);
			if (fresh && tile->id() == current) tile->showFrame(_remote);
			if (fresh && tile->id() == u"!self") tile->showFrame(_local);
			tile->show();
		}
		arrange();
	}

	void tileFrame(const QString &id, const QImage &image) {
		for (auto tile : _tiles) {
			if (tile->id() != id) continue;
			if (id != u"!self" && !image.isNull()) countFrame(tile->isScreen(), false);
			tile->showFrame(image, id != u"!self");
		}
	}

	void setFrame(const QImage &image, bool local) {
		if (local) _local = image;
		else {
			_remote = image;
			if (image.isNull()) _expire.stop();
			else _expire.start(3500);
		}
		if (!_tiles.isEmpty()) tileFrame(local ? u"!self"_q : _primary, image);
		else {
			if (!local && !image.isNull()) {
				countFrame(_kind == u"screen", false);
				_pendingPaint = true;
			}
			update();
		}
	}

protected:
	void mouseReleaseEvent(QMouseEvent *event) override {
		if (immersive && event->button() == Qt::LeftButton && restore) {
			restore();
			return;
		}
		QWidget::mouseReleaseEvent(event);
	}

	void keyPressEvent(QKeyEvent *event) override {
		if (immersive && (event->key() == Qt::Key_Space || event->key() == Qt::Key_Return) && restore) {
			restore();
			return;
		}
		QWidget::keyPressEvent(event);
	}

	void resizeEvent(QResizeEvent *event) override {
		QWidget::resizeEvent(event);
		arrange();
		placeAvatar();
	}

	void paintEvent(QPaintEvent *) override {
		auto p = QPainter(this);
		p.setRenderHint(QPainter::Antialiasing);
		if (!_tiles.isEmpty()) return;
		p.setRenderHint(QPainter::SmoothPixmapTransform);
		const auto draw = [&](const QImage &frame, const QRect &area, bool pictureInPicture) {
			if (frame.isNull()) return;
			const auto size = frame.size().scaled(area.size(), Qt::KeepAspectRatio);
			auto target = QRect(QPoint(), size);
			if (pictureInPicture) target.moveBottomRight(area.bottomRight());
			else target.moveCenter(area.center());
			auto mask = QPainterPath();
			mask.addRoundedRect(target, st::radius, st::radius);
			p.save();
			p.setClipPath(mask);
			p.drawImage(target, frame);
			p.restore();
			if (pictureInPicture) {
				p.setPen(QPen(QColor(255, 255, 255, 150), st::line));
				p.drawPath(mask);
			}
		};
		if (_watching) {
			if (_remote.isNull()) {
				p.setPen(QColor(0xD4E5F6));
				p.drawText(rect(), Qt::AlignCenter, tr("Waiting for video…"));
			}
			draw(_remote, rect(), false);
			if (_pendingPaint && !_remote.isNull()) countFrame(_kind == u"screen", true);
			_pendingPaint = false;
		} else {
			const auto size = std::max(0, std::min(st::callAvatar, height() - st::inset * 2));
			auto area = QRect(0, 0, size, size);
			area.moveCenter(rect().center());
			p.setBrush(QColor(255, 255, 255, 15));
			p.setPen(Qt::NoPen);
			p.drawEllipse(area.marginsAdded(QMargins(st::inset, st::inset, st::inset, st::inset)));
			p.setBrush(QColor(255, 255, 255, 25));
			p.drawEllipse(area.marginsAdded(QMargins(st::gap, st::gap, st::gap, st::gap)));
		}
		if (!immersive && !_local.isNull()) {
			auto area = QRect(0, 0, std::min(width() / 4, st::callPreview),
				std::min(height() / 2, st::callPreview));
			area.moveBottomRight(rect().bottomRight() - QPoint(st::gap, st::gap));
			draw(_local, area, true);
		}
	}

private:
	// Count frames delivered by the decoder separately from Qt paints.
	// Repaints of a cached image and local camera previews never count.
	void countFrame(bool screen, bool painted) {
#ifdef Q_OS_MACOS
		auto &counts = screen ? _screenCounts : _cameraCounts;
		if (painted) ++counts.painted;
		else ++counts.decoded;
		const auto count = painted ? counts.painted : counts.decoded;
		// A low-rate screen can take many seconds to paint 15 frames.
		auto &last = painted ? counts.lastPaint : counts.lastDecode;
		if (count == 1 || count == 30 || last.elapsed() >= 1000) {
			last.start();
			static const auto log = os_log_create("app.shenzhen.szchat", "call-video");
			os_log(log, "Remote video kind=%{public}s decoded=%{public}d painted=%{public}d",
				screen ? "screen" : "camera", counts.decoded, counts.painted);
		}
#else
		Q_UNUSED(screen);
		Q_UNUSED(painted);
#endif
	}

	void arrange() {
		const auto count = int(_tiles.size());
		if (!count) return;
		const auto columns = (count == 5 || (count == 3 && width() > height() * 2)) ? 3 : 2;
		const auto rows = (count + columns - 1) / columns;
		const auto h = std::max(1, (height() - st::gap * (rows - 1)) / rows);
		const auto w = std::clamp((width() - st::gap * (columns - 1)) / columns, 1, h * 16 / 9);
		for (auto i = 0; i < count; ++i) {
			const auto row = i / columns;
			const auto items = std::min(columns, count - row * columns);
			const auto start = (width() - items * w - (items - 1) * st::gap) / 2;
			_tiles[i]->setGeometry(start + (i % columns) * (w + st::gap), row * (h + st::gap), w, h);
		}
	}

	void placeAvatar() {
		const auto size = std::max(0, std::min(st::callAvatar, height() - st::inset * 2));
		auto area = QRect(0, 0, size, size);
		area.moveCenter(rect().center());
		_face.setFixedSize(size, size);
		_face.move(area.topLeft());
		_face.setVisible(!_watching && size > st::icon);
	}

	Avatar _face = Avatar({}, {}, st::callAvatar);
	QString _name;
	QJsonObject _avatar;
	bool _watching = false;
	bool _pendingPaint = false;
#ifdef Q_OS_MACOS
	struct VideoCounts {
		int decoded = 0;
		int painted = 0;
		QElapsedTimer lastPaint;
		QElapsedTimer lastDecode;
	} _cameraCounts, _screenCounts;
#endif
	QImage _local;
	QImage _remote;
	QList<ChatGalleryTile*> _tiles;
	QString _primary, _kind, _publisher;
	QTimer _expire;

};

ChatCallPanel::ChatCallPanel(QWidget *parent) : QWidget(parent) {
	ChatHide::plain(this);
	setObjectName(u"callPanel"_q);
	setAccessibleName(tr("Call"));
	setStyleSheet(uR"(
		QLabel, QCheckBox { color: #d5e6f6; background: transparent; }
		QPushButton { color: white; background: rgba(255,255,255,30); border: none; border-radius: $radius; padding: $gap $inset; }
		QPushButton:focus { border: 1px solid white; }
		QPushButton:hover { background: rgba(255,255,255,55); }
		QPushButton#viewVideo, QPushButton#confirmScreen { background: white; color: #15304a; }
	)"_q.replace(u"$radius"_q, QString::number(st::radius) + u"px"_q)
		.replace(u"$gap"_q, QString::number(st::gap) + u"px"_q)
		.replace(u"$inset"_q, QString::number(st::inset) + u"px"_q));
	const auto layout = new QVBoxLayout(this);
	layout->setContentsMargins(st::callInset, st::margin, st::callInset, st::inset);
	layout->setSpacing(st::gap);
	_header = new QWidget();
	const auto header = new QVBoxLayout(_header);
	header->setContentsMargins(0, 0, 0, 0);
	header->setSpacing(st::gap);
	layout->addWidget(_header);
	const auto top = new QHBoxLayout();
	_route = label({}, u"meta"_q);
	_route->setObjectName(u"callRoute"_q);
	top->addWidget(_route);
	top->addStretch();
	_hideControls = button(tr("Hide controls"), u"hideCallControls"_q);
	_hideControls->setToolTip(tr("Click the video or press Esc to show controls again."));
	top->addWidget(_hideControls);
	connect(_hideControls, &QPushButton::clicked, this, [this] { setControlsHidden(true); });
	_chats = button(tr("Back to chats"), u"callChats"_q);
	top->addWidget(_chats);
	_tools = top;
	header->addLayout(top);
	_peer = new Elided({}, {}, Qt::AlignCenter);
	_peer->setObjectName(u"callPeer"_q);
	_peer->setStyleSheet(u"color:white;font-size:%1px;font-weight:600;"_q.arg(st::callName));
	header->addWidget(_peer);
	_status = centered(u"callStatus"_q, u"font-size:%1px;"_q.arg(st::title));
	header->addWidget(_status);
	_stage = new Stage();
	_stage->pin = [this](QString id) {
		if (active() && _wantView && focusSource && ChatGallery::tiled(_call)) focusSource(id);
	};
	_stage->restore = [this] { showControls(); };
	layout->addWidget(_stage, 1);
	_footer = new QWidget();
	const auto footer = new QVBoxLayout(_footer);
	footer->setContentsMargins(0, 0, 0, 0);
	footer->setSpacing(st::gap);
	layout->addWidget(_footer);
	_error = centered(u"callError"_q, u"color:#ffd2d2;"_q);
	_error->setWordWrap(true);
	_error->hide();
	footer->addWidget(_error);
	_hint = centered(u"callHint"_q, u"font-size:%1px;"_q.arg(st::text));
	footer->addWidget(_hint);
	const auto video = new QHBoxLayout();
	video->addStretch();
	_sources = button({}, u"callSources"_q);
	_sources->setMinimumHeight(st::button);
	video->addWidget(_sources);
	_grid = button(tr("Grid"), u"callGrid"_q);
	_grid->setMinimumHeight(st::button);
	video->addWidget(_grid);
	connect(_grid, &QPushButton::clicked, this, [this] {
		if (active() && _wantView && focusSource && ChatGallery::supported(_call)) {
			focusSource(flag(_call, "video_grid") ? QString() : ChatGallery::Grid);
		}
	});
	connect(_sources, &QPushButton::clicked, this, &ChatCallPanel::chooseSource);
	_view = button({}, u"viewVideo"_q);
	_view->setMinimumHeight(st::button);
	video->addWidget(_view);
	_textPriority = new QCheckBox(tr("Text priority"));
	_textPriority->setObjectName(u"screenTextPriority"_q);
	_textPriority->setToolTip(tr("Keep text clear when bandwidth is limited."));
	video->addWidget(_textPriority);
	connect(_textPriority, &QCheckBox::clicked, this, [this](bool enabled) {
		if (active() && setTextPriority) setTextPriority(enabled);
	});
	video->addStretch();
	footer->addLayout(video);
	_confirm = new QWidget();
	const auto confirmation = new QHBoxLayout(_confirm);
	confirmation->setContentsMargins(0, 0, 0, 0);
	const auto cancel = button(tr("Cancel"), u"cancelScreen"_q);
	const auto share = button(tr("Continue"), u"confirmScreen"_q);
	confirmation->addWidget(cancel);
	confirmation->addWidget(share);
	footer->addWidget(_confirm, 0, Qt::AlignHCenter);
	const auto controls = new QHBoxLayout();
	controls->setSpacing(st::inset);
	controls->addStretch();
	_mute = new Button(u"muteCall"_q);
	_camera = new Button(u"callCamera"_q);
	_screen = new Button(u"callScreen"_q);
	_end = new Button(u"endCall"_q);
	_answer = new Button(u"answerCall"_q);
	for (const auto b : { _mute, _camera, _screen, _end, _answer }) controls->addWidget(b);
	controls->addStretch();
	footer->addLayout(controls);
	connect(_answer, &QAbstractButton::clicked, this, [this] { request(Action::Answer); });
	connect(_end, &QAbstractButton::clicked, this, [this] { request(Action::End); });
	connect(_mute, &QAbstractButton::clicked, this, [this] {
		request(flag(_call, "muted") ? Action::Unmute : Action::Mute);
	});
	connect(_camera, &QAbstractButton::clicked, this, [this] {
		request(flag(_call, "camera") ? Action::CameraOff : Action::CameraOn);
	});
	connect(_screen, &QAbstractButton::clicked, this, [this, cancel] {
		if (flag(_call, "screen")) request(Action::ScreenOff);
		else {
			_confirmScreen = true;
			updateButtons();
			cancel->setFocus();
		}
	});
	connect(cancel, &QAbstractButton::clicked, this, [this] {
		_confirmScreen = false;
		updateButtons();
	});
	connect(share, &QAbstractButton::clicked, this, [this] {
		if (!_confirmScreen || !active()) return;
		_confirmScreen = false;
		if (_wantView || flag(_call, "viewing")) request(Action::Hide);
		request(Action::ScreenOn);
		updateButtons();
	});
	connect(_view, &QAbstractButton::clicked, this, [this] {
		request(_wantView ? Action::Hide : Action::View);
	});
	connect(_chats, &QAbstractButton::clicked, this, [this] {
		if (canCollapse()) request(Action::Chats);
	});
	_clock.setInterval(1000);
	connect(&_clock, &QTimer::timeout, this, &ChatCallPanel::updateTime);
	_warnDelay.setSingleShot(true);
	connect(&_warnDelay, &QTimer::timeout, this, [this] {
		_atRisk = true;
		updateButtons();
	});
	_dismiss.setSingleShot(true);
	connect(&_dismiss, &QTimer::timeout, _error, &QWidget::hide);
	setCall({});
}

bool ChatCallPanel::active() const {
	return str(_call, "state") == u"active";
}

bool ChatCallPanel::canCollapse() const {
	return active() && !_confirmScreen && !_wantView
		&& !flag(_call, "camera") && !flag(_call, "screen") && !flag(_call, "viewing");
}

QString ChatCallPanel::peer() const {
	return _peer->text();
}

QString ChatCallPanel::duration() const {
	const auto seconds = _elapsed.isValid() ? _elapsed.elapsed() / 1000 : 0;
	const auto pad = [](qint64 n) { return QString::number(n).rightJustified(2, u'0'); };
	const auto hours = seconds / 3600;
	return (hours ? pad(hours) + u":"_q : QString()) + pad(seconds / 60 % 60)
		+ u":"_q + pad(seconds % 60);
}

void ChatCallPanel::updateTime() {
	if (!active()) return;
	_status->setText(flag(_call, "reconnecting") ? tr("Reconnecting…")
		: flag(_call, "continuing") ? tr("Call continues · %1").arg(duration()) : duration());
}

void ChatCallPanel::chooseSource() {
	if (!active() || !focusSource || !_sources->isVisible()) return;
	const auto sources = _call[u"video_sources"].toArray();
	const auto callId = str(_call, "call_id");
	const auto choice = flag(_call, "video_grid") ? ChatGallery::Grid : str(_call, "video_focus");
	const auto choose = [=, this](const QString &id) {
		if (!active() || !focusSource || !_sources->isVisible() || str(_call, "call_id") != callId
			|| _call[u"video_sources"].toArray() != sources || choice == id) return;
		if (!ChatGallery::supported(_call) && (_wantView || flag(_call, "viewing"))) request(Action::Hide);
		focusSource(id);
	};
	auto entries = QList<Choice>();
	auto people = 0;
	const auto add = [&](QString id, QString label, bool always = false) {
		entries.append({ id, label, true, id == choice, always });
		people += always ? 0 : 1;
	};
	add({}, tr("Automatic"), true);
	if (ChatGallery::supported(_call)) add(ChatGallery::Grid, tr("Grid"), true);
	for (const auto value : sources) {
		const auto entry = value.toObject();
		const auto id = str(entry, "id");
		const auto kind = str(entry, "kind");
		if (!id.isEmpty() && (kind == u"camera" || kind == u"screen")) {
			add(id, sourceLabel(str(entry, "name"), kind));
		}
	}
	if (people > ListSearch::kShort) {
		const auto list = pickFrom(this, _sources->mapToGlobal(QPoint()), st::sideWidth, entries, choose);
		list->move(list->x(), std::max(0, _sources->mapToGlobal(QPoint()).y() - list->height()));
		return;
	}
	const auto menu = new QMenu(this);
	menu->setObjectName(u"callSourceMenu"_q);
	menu->setAttribute(Qt::WA_DeleteOnClose);
	for (const auto &entry : entries) {
		auto text = menu->fontMetrics().elidedText(entry.text, Qt::ElideRight, st::sideWidth);
		const auto item = menu->addAction(text.replace(u"&"_q, u"&&"_q), this, [=] { choose(entry.id); });
		item->setData(entry.id);
		item->setCheckable(true);
		item->setChecked(entry.checked);
	}
	menu->popup(_sources->mapToGlobal(QPoint(0, -menu->sizeHint().height())));
}

void ChatCallPanel::request(Action action) {
	if (!perform) return;
	if (action == Action::View) {
		if (!active() || !sourceOffered(_call) || flag(_call, "screen")) return;
		_wantView = true;
	} else if (action == Action::Hide || action == Action::End) {
		_wantView = false;
		_stage->setFrame({}, false);
	}
	perform(action);
}

void ChatCallPanel::showControls() {
	setControlsHidden(false);
}

void ChatCallPanel::setControlsHidden(bool hidden) {
	if (_controlsHidden == hidden || (hidden && (!active() || !_wantView))) return;
	_controlsHidden = hidden;
	_header->setVisible(!hidden);
	_footer->setVisible(!hidden);
	layout()->setContentsMargins(hidden ? QMargins() : QMargins(st::callInset, st::margin, st::callInset, st::inset));
	_stage->immersive = hidden;
	_stage->setAccessibleName(hidden ? tr("Show call controls. Click or press Escape.") : tr("Call video"));
	_stage->setFocusPolicy(hidden ? Qt::StrongFocus : Qt::NoFocus);
	if (hidden) _stage->setFocus();
	else if (_hideControls->isVisible()) _hideControls->setFocus();
	_stage->update();
}

void ChatCallPanel::setError(const QString &text) {
	showControls();
	_error->setText(text);
	_error->setVisible(!text.isEmpty());
	_dismiss.start(4400);
}

void ChatCallPanel::setCall(const QJsonObject &state, const QJsonObject &avatar) {
	const auto same = !str(state, "call_id").isEmpty()
		&& str(_call, "call_id") == str(state, "call_id")
		&& str(_call, "conversation_id") == str(state, "conversation_id");
	const auto previous = same && active();
	if (!same) {
		_error->hide();
		_confirmScreen = false;
		_stage->resetVideoCounts();
		_stage->configure({}, {}, false, false);
	}
	if (!same || !flag(state, "conference_media") || flag(state, "reconnecting")
		|| _call[u"video_sources"] != state[u"video_sources"]) {
		if (const auto menu = findChild<QMenu*>(u"callSourceMenu"_q)) menu->close();
	}
	const auto gallery = ChatGallery::supported(_call) && ChatGallery::supported(state);
	if (!previous || (!gallery && (!sourceOffered(state) || str(_call, "video_kind") != str(state, "video_kind")
		|| str(_call, "video_source") != str(state, "video_source")
		|| str(_call, "video_source_name") != str(state, "video_source_name")
		|| str(_call, "video_focus") != str(state, "video_focus")))
		|| flag(_call, "continuing") != flag(state, "continuing")
		|| !flag(state, "viewing") || flag(state, "screen")) _wantView = false;
	if (flag(state, "auto_view") && flag(state, "viewing") && !flag(state, "screen")
			&& sourceOffered(state)) _wantView = true;
	_call = state;
	const auto status = str(state, "state");
	if (active() && !previous) {
		_elapsed.start();
		_clock.start();
	} else if (!active()) {
		_elapsed.invalidate();
		_clock.stop();
		_confirmScreen = false;
	}
	_peer->setText(str(state, "name"));
	_stage->configure(peer(), avatar,
		active() && _wantView && (sourceOffered(state)
			|| (gallery && !str(state, "video_focus").isEmpty())),
		active() && flag(state, "camera") && !flag(state, "screen"));
	_stage->gallery(state);
	const auto method = directRoute(state);
	const auto room = flag(state, "conference");
	const auto total = state.value("participants").toInt();
	const auto unready = room && active() && total >= 3 && flag(state, "conference_media")
		&& !flag(state, "reconnecting") && str(state, "transport") == u"mixed"
		&& state.value("continuity_ready").isBool() && !flag(state, "continuity_ready");
	if (!same || !unready) {
		_warnDelay.stop();
		_atRisk = false;
	}
	if (unready && !_atRisk && !_warnDelay.isActive()) _warnDelay.start(4000);
	auto groupLine = tr("Encrypted · Group call");
	if (room && active()) groupLine += total == 1 ? tr(" · Waiting for others") : tr(" · %1 people").arg(total);
	if (room && !method.isEmpty()) groupLine += u" · "_q + method;
	_route->setText(room ? groupLine
		: method.isEmpty() ? tr("Encrypted")
		: tr("Encrypted · %1").arg(method));
	if (active()) updateTime();
	else _status->setText(status == u"incoming" ? tr("Incoming call")
		: flag(state, "connecting") ? tr("Connecting…") : tr("Calling…"));
	if (status == u"incoming" && flag(state, "busy")) _status->setText(tr("Answering…"));
	updateButtons();
}

void ChatCallPanel::suspendVideo() {
	if (!active()) return;
	_confirmScreen = false;
	if (_wantView || flag(_call, "viewing")) request(Action::Hide);
	if (flag(_call, "camera")) request(Action::CameraOff);
	updateButtons();
}

void ChatCallPanel::setLocalFrame(const QImage &frame) {
	if (active() && flag(_call, "camera") && !flag(_call, "screen")) {
		_stage->setFrame(frame, true);
	}
}

void ChatCallPanel::setTileFrame(const QString &id, const QImage &frame) {
	if (_wantView && flag(_call, "viewing") && active() && ChatGallery::tiled(_call)
			&& id != str(_call, "video_source") && !flag(_call, "screen")) _stage->tileFrame(id, frame);
}

void ChatCallPanel::setRemoteFrame(const QImage &frame) {
	if (_wantView && flag(_call, "viewing") && active()
		&& !flag(_call, "screen") && sourceOffered(_call)) {
		_stage->setFrame(frame, false);
	}
}

void ChatCallPanel::updateButtons() {
	const auto muted = flag(_call, "muted");
	const auto camera = flag(_call, "camera");
	const auto screen = flag(_call, "screen");
	const auto incoming = str(_call, "state") == u"incoming";
	const auto outgoing = str(_call, "state") == u"outgoing";
	const auto group = flag(_call, "conference");
	const auto multiple = group && flag(_call, "conference_media");
	const auto canSend = (!group || multiple || flag(_call, "host"))
		&& !flag(_call, "reconnecting") && flag(_call, "video_ready") && !str(_call, "video_send_codec").isEmpty();
	const auto canView = flag(_call, "video_ready") && !str(_call, "video_receive_codec").isEmpty();
	if (!canSend || camera || screen) _confirmScreen = false;
	const auto remote = active() && canView && !screen && !_confirmScreen && sourceOffered(_call);
	const auto canHide = active() && _wantView && !screen && !_confirmScreen;
	if (!canHide) showControls();
	_hideControls->setVisible(canHide);
	_textPriority->setVisible(active() && (screen || _confirmScreen));
	_textPriority->setChecked(_call.value("text_priority").toBool(true));
	_chats->setVisible(canCollapse());
	_answer->setVisible(incoming);
	_answer->setEnabled(!flag(_call, "busy"));
	_answer->showAction(tr("Answer"), u"call"_q, QColor(0x138458));
	_end->setVisible(active() || incoming || outgoing);
	const auto leave = group && (multiple || !flag(_call, "host"));
	_end->showAction(incoming ? tr("Decline") : leave ? tr("Leave") : tr("End call"),
		u"hangup"_q, QColor(0xD53341));
	_mute->setVisible(active());
	_mute->showAction(muted ? tr("Unmute") : tr("Mute"),
		muted ? u"muted"_q : u"microphone"_q, QColor(0x34516C), muted);
	_camera->setVisible(active() && !screen && !_confirmScreen && (canSend || camera));
	_camera->showAction(camera ? tr("Stop video") : tr("Start video"),
		camera ? u"cameraOff"_q : u"camera"_q, QColor(0x34516C), camera);
	_screen->setVisible(active() && !camera && !_confirmScreen && (canSend || screen));
	_screen->showAction(screen ? tr("Stop sharing") : tr("Share screen"),
		u"screen"_q, QColor(0x34516C), screen);
	_sources->setVisible(active() && multiple && !screen && !_confirmScreen
		&& !flag(_call, "reconnecting") && !_call[u"video_sources"].toArray().isEmpty());
	const auto gallery = ChatGallery::supported(_call);
	const auto tiles = ChatGallery::tiled(_call);
	const auto manual = flag(_call, "video_grid");
	_grid->setVisible(gallery && _wantView && !_confirmScreen && (manual || (!tiles
		&& (_call[u"video_sources"].toArray().size() > 1 || !str(_call, "video_focus").isEmpty()))));
	_grid->setText(manual ? tr("Automatic") : tr("Grid"));
	const auto selected = tiles ? (manual ? tr("Grid") : tr("Automatic"))
		: gallery && !str(_call, "video_focus").isEmpty() && !sourceOffered(_call) ? tr("Focusing…")
		: sourceOffered(_call)
		? sourceLabel(str(_call, "video_source_name"), str(_call, "video_kind"))
		: tr("Choose video");
	auto display = _sources->fontMetrics().elidedText(selected, Qt::ElideRight, st::sideMin);
	_sources->setText(display.replace(u"&"_q, u"&&"_q) + u"  ▾"_q);
	_sources->setAccessibleName(tr("Choose video · %1").arg(selected));
	_view->setVisible(remote || (gallery && _wantView && !_confirmScreen));
	const auto sharing = str(_call, "video_kind") == u"screen";
	const auto viewText = _wantView ? tr("Hide video")
		: gallery ? tr("View group video")
		: sharing ? tr("View shared screen") : tr("View incoming video");
	_view->setText(viewText);
	_view->setAccessibleName(viewText);
	_view->setIcon(TelegramUi::icon(_wantView ? u"close"_q : u"viewer"_q, QColor(0x15304A)));
	_confirm->setVisible(_confirmScreen);
	auto note = incoming && multiple
		? tr("%1 mixes voices. Answering shares your microphone with the group. Members may connect directly if the host leaves.").arg(str(_call, "host_name"))
		: incoming && group ? tr("%1 hosts this call. Answering shares your microphone with the group.").arg(str(_call, "host_name"))
		: incoming ? tr("Answering turns on your microphone. Audio continues when minimized.")
		: outgoing ? tr("Your microphone starts when they answer.")
		: _confirmScreen && group ? tr("Everyone in the call can see what you share, including new arrivals. Sharing continues when minimized.")
		: _confirmScreen ? tr("Sharing continues when minimized. Notifications and private chats may be visible.")
		: (screen || camera) && flag(_call, "video_paused")
			? (screen ? tr("Screen sharing paused · Weak connection") : tr("Camera on · Video paused for weak connection"))
		: (screen || camera) && flag(_call, "video_probing") ? tr("Resuming video…")
		: screen ? tr("Sharing your screen")
		: camera ? tr("Camera on") : QString();
	if (gallery && remote && !_wantView && !_confirmScreen) {
		if (!note.isEmpty()) note += u" · "_q;
		note += tr("Includes new cameras and shared screens.");
	}
	if (muted && active()) note = note.isEmpty() ? tr("Microphone muted")
		: note + tr(" · Microphone muted");
	if (_atRisk && !_confirmScreen) {
		if (!note.isEmpty()) note += u" · "_q;
		note += tr("Some people may disconnect if you leave.");
	}
	_hint->setWordWrap(true);
	_hint->setText(note);
	_hint->setVisible(!note.isEmpty());
}

void ChatCallPanel::addTool(QWidget *tool) {
	_tools->addWidget(tool);
}

void ChatCallPanel::paintEvent(QPaintEvent *) {
	auto p = QPainter(this);
	auto bg = QLinearGradient(0, 0, 0, height());
	bg.setColorAt(0., QColor(0x235877));
	bg.setColorAt(.52, QColor(0x203D5B));
	bg.setColorAt(1., QColor(0x101E31));
	p.fillRect(rect(), bg);
}
