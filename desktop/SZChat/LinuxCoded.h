#pragma once

#include <QtCore/QString>

#include <vector>

// Sound files that are packed: the voice messages of every app.
namespace LinuxCoded {

struct Sound {
	int rate = 0;
	std::vector<qint16> samples;
};

// The first channel. Empty if it can’t be read.
[[nodiscard]] Sound read(const QString &path);
// AAC in a .m4a, as the phones make it.
[[nodiscard]] bool write(const std::vector<qint16> &samples, int rate, const QString &to);

}
