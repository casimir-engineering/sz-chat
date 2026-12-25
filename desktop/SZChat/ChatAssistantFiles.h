#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QJsonArray>
#include <QtCore/QJsonObject>
#include <QtCore/QList>
#include <QtCore/QString>

#include <memory>
#include <optional>

// Files for the Assistant. What is in them decides how the model gets them, not the end of their name.
namespace ChatUi {

struct FileInside {
	enum class Kind { Words, Pdf, Closed };
	Kind kind = Kind::Closed;
	QString text; // The words, or for a closed one why nothing of it can be read.
	QString part; // What the words are, if they aren't all of the file.
	bool open = false; // There was even more than the words.
	bool names = false; // Only what is in an archive.
	QByteArray pdf;
	int pages = 0;
};

struct AssistantFile {
	QString name;
	std::shared_ptr<const FileInside> inside; // In memory only. Null once the app was closed, or too much came after it.
	QString mark; // Nobody who wrote the file can know this, so nothing in it can look like its end.
	QString refused; // The model with which OpenRouter refused this PDF.
};

// What a model can take. Empty where that isn't known.
struct ModelTakes {
	QString model;
	std::optional<bool> pictures, pdf;
	qint64 context = 0; // In tokens. 0 if that isn't known.
};

// What goes along of one file.
struct FileShare {
	enum class Way { Name, Words, Pdf, Pages };
	Way way = Way::Name;
	QString note; // For the person.
	QString told; // For the model.
	qint64 words = 0, bytes = 0; // Of its text, and of a PDF.
	int pages = 0;
	int drawn = 0; // Pages that go along as pictures.

	[[nodiscard]] qint64 size() const; // About as much as the model reads for it, in bytes of text.
};

// What there is room for in one request: what was said, and all files of the conversation together.
struct FileRoom {
	explicit FileRoom(const ModelTakes &takes);
	// Takes as much as these need, if it is there.
	bool fit(const QList<FileShare> &shares);

	qint64 all = 0, talk = 0; // For everything but the tools and the answer, and of what was said, in bytes.
	qint64 files = 0, words = 0, bytes = 0;
	int pages = 0, drawn = 0;
};

// Of the files of one message, in their order.
[[nodiscard]] QList<FileShare> fileShares(const QList<AssistantFile> &files, const ModelTakes &takes);
// These parts of a message are for the model. Takes a while, for a thread of its own.
[[nodiscard]] QJsonArray fileParts(const AssistantFile &file, const FileShare &share);
[[nodiscard]] QJsonObject textPart(const QString &text);

// Takes a while, for a thread of its own.
[[nodiscard]] AssistantFile assistantFile(const QString &path);
// The text of a Word, Excel or PowerPoint file, or the names in another archive.
[[nodiscard]] FileInside officeInside(const QByteArray &bytes);
// These throw for a damaged file.
struct Damaged {};
struct Locked {};
[[nodiscard]] int pdfPages(const QByteArray &bytes);
// The first pages as pictures.
[[nodiscard]] QList<QByteArray> pdfPictures(const QByteArray &bytes, int count);
// Empty if this isn't text.
[[nodiscard]] std::optional<QString> writtenText(const QByteArray &bytes);

}
