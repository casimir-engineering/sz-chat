#pragma once

#include <QtCore/QObject>
#include <functional>

// Whether the person can see this computer’s screen: not while it is locked or dark. A window stays in front meanwhile.
namespace ChatScreen {

#if defined(Q_OS_MACOS) || defined(Q_OS_WIN) || defined(Q_OS_LINUX)
[[nodiscard]] bool away();
void watch(QObject *context, std::function<void()> changed);
#else
[[nodiscard]] inline bool away() { return false; }
inline void watch(QObject *, std::function<void()>) {}
#endif

}
