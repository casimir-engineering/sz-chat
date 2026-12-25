#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QString>

// A secret that stays on this computer, in the store the system has for them. Never asks the person anything:
// where the store can't be opened without a question, it counts as closed.
namespace ChatSecret {

enum class Result { Done, Missing, Closed };

// Whether this app has such a store at all.
[[nodiscard]] bool kept();
[[nodiscard]] Result read(const QString &owner, QString *secret);
[[nodiscard]] Result write(const QString &owner, const QString &secret);
[[nodiscard]] Result forget(const QString &owner);
// For a file that nobody else can read, with a key of its own in the same store. Missing: this can never be opened again.
[[nodiscard]] Result seal(const QString &owner, const QByteArray &plain, QByteArray *sealed);
[[nodiscard]] Result unseal(const QString &owner, const QByteArray &sealed, QByteArray *plain);

}
