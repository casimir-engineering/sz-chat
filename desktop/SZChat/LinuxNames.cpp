#include "ChatNames.h"
#include "DesktopPch.h"

#include <dlfcn.h>

#include <vector>

namespace {

// The ICU that comes with Qt in the app. Without it the app sorts by the names themselves.
class Pinyin {
public:
	Pinyin() {
		const auto library = dlopen("libicui18n.so.73", RTLD_LAZY | RTLD_LOCAL);
		if (!library) return;
		const auto open = reinterpret_cast<Open>(dlsym(library, "utrans_openU_73"));
		_change = reinterpret_cast<Change>(dlsym(library, "utrans_transUChars_73"));
		// Reads family names as such: 曾 is Zeng, 单 is Shan.
		auto status = 0;
		if (open && _change) _rule = open(u"Han-Latin/Names", -1, 0, nullptr, 0, nullptr, &status);
		if (status > 0) _rule = nullptr;
	}

	QString say(const QString &name) const {
		if (!_rule || name.isEmpty()) return name;
		const auto length = int(name.size());
		// A character has six letters at most, and a space.
		auto text = std::vector<char16_t>(size_t(length) * 8 + 16);
		std::copy_n(reinterpret_cast<const char16_t*>(name.utf16()), length, text.begin());
		auto size = length, limit = length, status = 0;
		_change(_rule, text.data(), &size, int(text.size()), 0, &limit, &status);
		return status > 0 ? name : QString::fromUtf16(text.data(), size);
	}

private:
	using Open = void *(*)(const char16_t *, int, int, const char16_t *, int, void *, int *);
	using Change = void (*)(const void *, char16_t *, int *, int, int, int *, int *);

	Change _change = nullptr;
	void *_rule = nullptr;
};

}

QString ChatUi::spokenName(const QString &name) {
	static const auto pinyin = Pinyin();
	auto spoken = pinyin.say(name).normalized(QString::NormalizationForm_D);
	spoken.removeIf([](QChar c) { return c.category() == QChar::Mark_NonSpacing; });
	return spoken;
}
