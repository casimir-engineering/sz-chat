QString canonicalDirectory(const QString &path) {
	const QFileInfo info(path);
	return info.isDir() && !info.isSymLink() ? info.canonicalFilePath() : QString();
}

bool insideDirectory(const QString &path, const QString &base) {
	return !path.isEmpty() && !base.isEmpty() && path.startsWith(base + '/', Qt::CaseInsensitive);
}

bool underTrialProfile(const QString &path) {
	return insideDirectory(canonicalDirectory(path), canonicalDirectory(qEnvironmentVariable("SZCHAT_MARKETPLACE_PROFILE")));
}

bool marketplaceGuard() {
	const auto privatePath = canonicalDirectory(qEnvironmentVariable("SZCHAT_MARKETPLACE_PROFILE"));
	const auto runner = canonicalDirectory(qEnvironmentVariable("RUNNER_TEMP"));
	return qEnvironmentVariable("GITHUB_ACTIONS") == "true" && qEnvironmentVariable("RUNNER_OS") == "Windows"
		&& qEnvironmentVariable("QT_QPA_PLATFORM") == "offscreen"
		&& insideDirectory(privatePath, runner)
		&& privatePath.compare(runner + "/szchat-marketplace-tab/profile", Qt::CaseInsensitive) == 0
		&& underTrialProfile(QDir::tempPath());
}

// Uses the real Qt splitter and search field, as in the Mac offscreen trial.
QPair<int, int> marketplaceSearch(ChatWindow &window) {
	auto *split = window.findChild<QSplitter *>("mainSplit");
	auto *search = window.findChild<QLineEdit *>("search");
	if (!split || !search) return {};
	const auto sizes = split->sizes();
	if (sizes.size() != 2 || sizes[0] + sizes[1] <= 400) return {};
	const auto width = sizes[0] + sizes[1];
	const auto minimum = search->fontMetrics().horizontalAdvance("Search") + 16;
	const auto measure = [&](int left) {
		split->setSizes({left, width - left});
		QApplication::processEvents();
		return search->isVisible() ? search->width() : 0;
	};
	const auto narrow = measure(270);
	const auto wide = measure(375);
	split->setSizes(sizes);
	QApplication::processEvents();
	return narrow >= minimum ? QPair<int, int>{narrow, wide} : QPair<int, int>{0, 0};
}
