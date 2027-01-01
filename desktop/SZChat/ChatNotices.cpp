#include "ChatFind.h"
#include "ChatWindowState.h"

#include <QtCore/QFile>
#include <QtWidgets/QDialog>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QPlainTextEdit>

using namespace ChatUi;

// The licenses of what the program contains. They have to come with every copy of it.
void ChatWindow::State::noticesPage() {
	if (dialog) return;
	auto file = QFile(u":/szchat/notices.txt"_q);
	if (!file.open(QIODevice::ReadOnly)) return;
	// Two empty lines before each part, whose first line is its name. What comes before the first part isn’t one.
	auto parts = QString::fromUtf8(file.readAll()).remove(u'\r').split(u"\n\n\n"_q, Qt::SkipEmptyParts);
	if (parts.size() < 2) return;
	parts.removeFirst();
#ifdef SZCHAT_WINDOWS_BITCHAT
	auto bitchat = QFile(u":/szchat/bitchat-notices.txt"_q);
	if (bitchat.open(QIODevice::ReadOnly)) {
		parts.append(QString::fromUtf8(bitchat.readAll()).remove(u'\r').split(u"\n\n\n"_q, Qt::SkipEmptyParts));
	}
#endif
	const auto popup = new QDialog(w);
	dialog = popup;
	popup->setObjectName(u"noticesDialog"_q);
	popup->setAttribute(Qt::WA_DeleteOnClose);
	popup->setWindowTitle(tr("Open-source licenses"));
	popup->setWindowModality(Qt::WindowModal);
	popup->resize(st::columnWidth * 8 / 5, st::columnWidth + st::margin * 4);
	const auto box = new QVBoxLayout(popup);
	box->setContentsMargins(st::margin, st::margin, st::margin, st::margin);
	box->setSpacing(st::inset);
	box->addWidget(label(tr("SZ Chat uses software and data made by others. These are their licenses."), u"meta"_q, true));

	const auto list = new QListWidget();
	list->setObjectName(u"noticeNames"_q);
	list->setAccessibleName(tr("Names"));
	list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
	for (const auto &part : parts) {
		const auto words = part.trimmed();
		const auto name = words.section(u'\n', 0, 0).trimmed();
		if (name.isEmpty()) continue;
		const auto item = new QListWidgetItem(name, list);
		item->setToolTip(name);
		item->setData(Qt::UserRole, words);
	}
	list->sortItems();
	const auto text = new QPlainTextEdit();
	text->setObjectName(u"notices"_q);
	text->setAccessibleName(tr("License"));
	text->setReadOnly(true);
	text->setTabChangesFocus(true);
	text->setStyleSheet(u"background:%1;border-radius:%2px;padding:%3px;"_q.arg(palette.wash.name()).arg(st::radius).arg(st::gap));
	connect(list, &QListWidget::currentItemChanged, text, [=](QListWidgetItem *item) {
		text->setPlainText(item ? item->data(Qt::UserRole).toString() : QString());
	});

	const auto both = new QHBoxLayout();
	both->setSpacing(st::inset);
	box->addLayout(both, 1);
	const auto names = new QVBoxLayout();
	names->setSpacing(st::inset);
	both->addLayout(names, 2);
	both->addWidget(text, 3);
	names->addWidget(list, 1);
	const auto search = ListSearch::above(list, names);
	// What is on the right is always one of those on the left.
	connect(search, &QLineEdit::textChanged, list, [=] {
		if (const auto now = list->currentItem(); now && !now->isHidden()) {
			now->setSelected(true);
			return;
		}
		for (auto i = 0; i < list->count(); ++i) {
			if (!list->item(i)->isHidden()) return list->setCurrentRow(i);
		}
		list->setCurrentItem(nullptr);
	});
	list->setCurrentRow(0);

	const auto choices = new QHBoxLayout();
	choices->addStretch();
	choices->addWidget(control(u"closeNotices"_q, tr("Close"), [=] { popup->close(); }));
	box->addLayout(choices);
	popup->show();
}
