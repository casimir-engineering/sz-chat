#include "UpdateDifference.h"

#include <QtCore/QCryptographicHash>
#include <QtCore/QDir>
#include <QtCore/QDirIterator>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QStorageInfo>
#include <QtCore/QtEndian>

#include <zstd.h>

#include <algorithm>
#include <memory>
#include <vector>

namespace {

constexpr auto kStart = QByteArrayView("SZTREE1\n");
constexpr auto kHead = 11; // Kind, length of the name, length of the contents.
constexpr auto kLargest = qint64(512) * 1024 * 1024;
constexpr auto kSpare = qint64(256) * 1024 * 1024;

enum Kind : quint8 { File, Program, Link, Folder };

QByteArray digest(const QString &path) {
	auto file = QFile(path);
	auto hash = QCryptographicHash(QCryptographicHash::Sha256);
	return file.open(QIODevice::ReadOnly) && hash.addData(&file) ? hash.result().toHex() : QByteArray();
}

bool pack(const QString &folder, const QString &path) {
	struct Item {
		QByteArray name;
		QString path;
	};
	auto items = std::vector<Item>();
	const auto root = QDir(folder);
	auto all = QDirIterator(folder, QDir::AllEntries | QDir::Hidden | QDir::System | QDir::NoDotAndDotDot, QDirIterator::Subdirectories);
	while (all.hasNext()) {
		const auto item = all.next();
#ifdef Q_OS_WIN
		// The installer adds what removes the app again. It makes no empty folders, so only files count.
		if (root.relativeFilePath(item).startsWith(u"unins000.") || all.fileInfo().isDir()) continue;
#endif
		items.push_back({ QFile::encodeName(root.relativeFilePath(item)), item });
	}
	std::sort(items.begin(), items.end(), [](const Item &a, const Item &b) { return a.name < b.name; });
	auto file = QFile(path);
	if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate) || file.write(kStart.data(), kStart.size()) != kStart.size()) return false;
	for (const auto &item : items) {
		const auto info = QFileInfo(item.path);
		auto kind = File;
		auto data = QByteArray();
		if (info.isSymLink()) {
			kind = Link;
			data = QFile::encodeName(info.readSymLink());
		} else if (info.isDir()) {
			kind = Folder;
		} else {
			auto source = QFile(item.path);
			if (!info.isFile() || !source.open(QIODevice::ReadOnly)) return false;
#ifndef Q_OS_WIN
			if (info.permissions() & QFile::ExeOwner) kind = Program;
#endif
			data = source.readAll();
			if (data.size() != info.size()) return false;
		}
		char head[kHead] = { char(kind) };
		qToLittleEndian(quint16(item.name.size()), head + 1);
		qToLittleEndian(quint64(data.size()), head + 3);
		if (file.write(head, kHead) != kHead || file.write(item.name) != item.name.size()
			|| file.write(data) != data.size()) return false;
	}
	return file.flush();
}

bool rebuild(const QString &from, const UpdateDifference &difference, const QString &path) {
	auto before = QFile(from), changes = QFile(difference.file), after = QFile(path);
	if (!before.open(QIODevice::ReadOnly) || !changes.open(QIODevice::ReadOnly)
		|| !after.open(QIODevice::ReadWrite | QIODevice::Truncate) || !after.resize(difference.size)) return false;
	// The files themselves as memory: nothing of this size is held twice.
	const auto prefix = before.map(0, before.size());
	const auto source = changes.map(0, changes.size());
	const auto target = after.map(0, after.size());
	if (!prefix || !source || !target || ZSTD_getFrameContentSize(source, changes.size()) != quint64(difference.size)) return false;
	const auto context = std::unique_ptr<ZSTD_DCtx, decltype(&ZSTD_freeDCtx)>(ZSTD_createDCtx(), &ZSTD_freeDCtx);
	return context
		&& !ZSTD_isError(ZSTD_DCtx_setParameter(context.get(), ZSTD_d_windowLogMax, 28))
		&& !ZSTD_isError(ZSTD_DCtx_refPrefix(context.get(), prefix, before.size()))
		&& ZSTD_decompressDCtx(context.get(), target, after.size(), source, changes.size()) == size_t(difference.size);
}

bool unpack(const QString &path, const QString &folder) {
	auto file = QFile(path);
	if (!file.open(QIODevice::ReadOnly) || file.read(kStart.size()) != kStart || !QDir().mkpath(folder)) return false;
	while (!file.atEnd()) {
		const auto head = file.read(kHead);
		if (head.size() != kHead) return false;
		const auto kind = quint8(head[0]);
		const auto length = qFromLittleEndian<quint16>(head.constData() + 1);
		const auto size = qFromLittleEndian<quint64>(head.constData() + 3);
		const auto name = QFile::decodeName(file.read(length));
		if (name.isEmpty() || size > quint64(file.size() - file.pos()) || kind > Folder) return false;
		if (name != QDir::cleanPath(name) || QDir::isAbsolutePath(name) || name == u".." || name.startsWith(u"../")) return false;
		const auto data = file.read(qint64(size));
		const auto item = folder + u'/' + name;
		if (quint64(data.size()) != size) return false;
		if (kind == Folder) {
			if (!QDir().mkdir(item)) return false;
		} else if (kind == Link) {
			if (!QFile::link(QFile::decodeName(data), item)) return false;
		} else {
			auto made = QFile(item);
			auto rights = QFile::ReadOwner | QFile::WriteOwner | QFile::ReadGroup | QFile::ReadOther;
			if (kind == Program) rights |= QFile::ExeOwner | QFile::ExeGroup | QFile::ExeOther;
			if (!made.open(QIODevice::WriteOnly | QIODevice::NewOnly) || made.write(data) != data.size()
				|| !made.flush() || !made.setPermissions(rights)) return false;
		}
	}
	return true;
}

}

bool RebuildUpdate(const QString &app, const UpdateDifference &difference, const QString &result, const QString &work) {
	if (difference.size < 1 || difference.size > kLargest) return false;
	// A file written through memory takes its room only then, and a full disk would end the app. So: room for the installed app
	// as a file, for what it becomes, and for that unpacked.
	if (QStorageInfo(work).bytesAvailable() < 3 * difference.size + kSpare) return false;
	const auto before = work + QStringLiteral("/before.app-file");
	const auto good = pack(app, before) && digest(before) == difference.from
		&& rebuild(before, difference, result) && digest(result) == difference.sha256;
	QFile::remove(before);
	if (!good) QFile::remove(result);
	return good;
}

bool ApplyUpdateDifference(const QString &app, const UpdateDifference &difference, const QString &result, const QString &work) {
	if (QFileInfo::exists(result)) return false;
	const auto after = work + QStringLiteral("/after.app-file");
	const auto good = RebuildUpdate(app, difference, after, work) && unpack(after, result);
	QFile::remove(after);
	if (!good) QDir(result).removeRecursively();
	return good;
}
