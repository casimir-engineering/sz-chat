#include "ChatPictures.h"
#include "ChatPreview.h"
#include "ChatWindowState.h"

#include <QtCore/QDir>
#include <QtWidgets/QApplication>

#include <memory>

using namespace ChatUi;

namespace {

constexpr auto kCode = 300;
constexpr auto kNote = 2500;

}

// One’s own code in a linked app is behind a right click, and nobody would look for it there.
void ChatWindow::State::tellTabCode(int index) {
	delete tabNote;
	if (index < 0 || !(QApplication::mouseButtons() & Qt::LeftButton)) return;
	const auto app = appTabs->tabData(index).toString().mid(4);
	if (str(linkedApp(app), "contact_code").isEmpty()) return;
	tabNote = new QLabel(tr("Right-click for your QR code"), w);
	tabNote->setObjectName(u"tabNote"_q);
	tabNote->setAttribute(Qt::WA_TransparentForMouseEvents);
	tabNote->adjustSize();
	const auto tab = appTabs->tabRect(index);
	const auto place = appTabs->mapTo(w, tab.bottomLeft());
	tabNote->move(std::clamp(place.x(), st::gap, std::max(st::gap, w->width() - tabNote->width() - st::gap)), place.y() + st::unit);
	tabNote->show();
	tabNote->raise();
	QTimer::singleShot(kNote, tabNote, &QObject::deleteLater);
}

// The app gave the text inside its own code. It is only drawn: never opened, shown as text, or handed to anyone but a camera.
void ChatWindow::State::showTabCode(const QString &app) {
	const auto name = str(linkedApp(app), "name");
	if (dialog || name.isEmpty()) return;
	delete tabNote;
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"tabCode"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowModality(Qt::WindowModal);
	popup->setWindowTitle(tr("Your %1 QR code").arg(name));
	popup->setFixedWidth(kCode + 2 * st::margin);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::gap);
	const auto title = label(popup->windowTitle(), u"title"_q, true);
	ChatHide::plain(title);
	title->setAlignment(Qt::AlignCenter);
	box->addWidget(title);
	const auto code = ChatHide::personal(new QLabel());
	code->setObjectName(u"tabCodePicture"_q);
	code->setAccessibleName(popup->windowTitle());
	code->setAlignment(Qt::AlignCenter);
	box->addWidget(code, 0, Qt::AlignCenter);
	const auto words = label({}, u"meta"_q, true);
	words->setObjectName(u"tabCodeWords"_q);
	words->setAlignment(Qt::AlignCenter);
	box->addWidget(words);
	const auto foot = new QHBoxLayout();
	foot->addWidget(control(u"closeTabCode"_q, tr("Close"), [popup] { popup->reject(); }));
	foot->addStretch();
	const auto share = button(tr("Share"), u"shareTabCode"_q, u"primary"_q);
	foot->addWidget(share);
	box->addLayout(foot);
	const auto given = std::make_shared<QString>();
	connect(share, &QPushButton::clicked, share, [=, this] {
		const auto file = QDir::temp().filePath(u"QR code.png"_q);
		if (!codePicture(*given, 1024).save(file, "PNG")
			|| !ChatPreview::share(share, file, tr("To add me in %1, scan this code there.").arg(name))) {
			notify(tr("Couldn’t share the code."));
		}
	});
	tabCode = [=, this, guard = QPointer<QDialog>(popup)] {
		if (!guard) return;
		const auto text = str(linkedApp(app), "contact_code");
		if (text.isEmpty()) return guard->reject();
		if (text == *given) return;
		*given = text;
		const auto ratio = popup->devicePixelRatioF();
		auto picture = QPixmap::fromImage(codePicture(text, qRound(kCode * ratio)));
		picture.setDevicePixelRatio(ratio);
		const auto drawn = !picture.isNull();
		code->setPixmap(picture);
		code->setVisible(drawn);
		share->setVisible(drawn);
		words->setText(drawn ? tr("Others scan this in %1 to add you there.").arg(name)
			: tr("This QR code can’t be shown. You find it in %1 itself.").arg(name));
		popup->adjustSize();
	};
	tabCode();
	popup->show();
}
