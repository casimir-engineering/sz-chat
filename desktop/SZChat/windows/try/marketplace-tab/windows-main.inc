int main(int argc, char **argv) {
	if (argc != 2 || QByteArray(argv[1]) != "--marketplace" || !marketplaceGuard()) return 2;
	auto app = QApplication(argc, argv);
	QStandardPaths::setTestModeEnabled(true);
	app.setApplicationName("SZ Chat Marketplace Trial");
	app.setOrganizationName("SZ Chat Marketplace Trial");
	if (app.platformName() != "offscreen" || QFileInfo::exists(app.applicationDirPath() + "/szchat-helper.exe")) return 2;
	return checkMarketplace();
}
