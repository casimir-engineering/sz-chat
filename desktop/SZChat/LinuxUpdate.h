#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>

// What the updater of WinUpdate.cpp needs from Linux.
namespace LinuxUpdate {

// ECDSA on P-256 with SHA-256. Both as DER.
[[nodiscard]] bool signedBy(const QByteArray &payload, const QByteArray &signature, const QByteArray &publicKey);
// Whether this copy is a single file that can be replaced.
[[nodiscard]] bool possible();
// Puts the new file in the place of this one, waits for this process and opens it. The old one comes back if that fails.
void install(const QString &file, const QByteArray &sha256, int build);

}
