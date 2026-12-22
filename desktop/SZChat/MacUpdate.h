#pragma once

#include <functional>

class QPushButton;
class QString;

void StartMacUpdates(
	QPushButton *button,
	std::function<bool(const QString &)> approve,
	std::function<void(const QString &)> notify);
void MacUpdateHint(int build);
void FinishMacUpdates();
