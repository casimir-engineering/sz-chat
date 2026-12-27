#include "ChatWindowState.h"

#include <QtCore/QFile>
#include <QtWidgets/QDialog>
#include <QtWidgets/QPlainTextEdit>

using namespace ChatUi;

// The licenses of the libraries that the program contains. They have to come with every copy of it.
void ChatWindow::State::noticesPage() {
	if (dialog) return;
	auto file = QFile(u":/szchat/notices.txt"_q);
	if (!file.open(QIODevice::ReadOnly)) return;
	auto words = QString::fromUtf8(file.readAll()).remove(u'\r');
	// Its first lines are about another app that the same libraries are in.
	if (const auto first = words.indexOf(u"\n\n\n"_q); first > 0) words = words.mid(first).trimmed();
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"noticesDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Open-source licenses"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth + st::margin * 4, st::columnWidth + st::margin * 4);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	box->addWidget(label(tr("SZ Chat uses software and data made by others. These are the licenses of some of them."), u"meta"_q, true));
	const auto text = new QPlainTextEdit(words);
	text->setObjectName(u"notices"_q);
	text->setAccessibleName(tr("Open-source licenses"));
	text->setReadOnly(true);
	text->setTabChangesFocus(true);
	text->setStyleSheet(u"background:%1;border-radius:%2px;padding:%3px;"_q.arg(palette.wash.name()).arg(st::radius).arg(st::gap));
	box->addWidget(text, 1);
	const auto choices = new QHBoxLayout();
	choices->addStretch();
	choices->addWidget(control(u"closeNotices"_q, tr("Close"), [=] { popup->close(); }));
	box->addLayout(choices);
	popup->show();
}
