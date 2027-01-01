#pragma once

#include "PeripheralBackend.h"

#include <map>
#include <mutex>
#include <utility>

namespace WinBitchat {

// One instance per native provider lease. A finish callback owns that write's
// SDK deferral and must complete it even when no ATT reply remains possible.
// The registration path may run on a WinRT thread. Invoke decision and close on
// the Qt owner thread, and keep every callback safe for either thread.
class AttDeferralGate final {
public:
	using Finish = std::function<void(WriteAdmission)>;
	~AttDeferralGate() { close(); }

	quint64 reserve(Finish finish) {
		if (!finish) return 0;
		{
			std::lock_guard guard(_mutex);
			if (!_closed && _pending.size() < 16) {
				const auto id = ++_next;
				_pending.emplace(id, std::move(finish));
				return id;
			}
		}
		call(finish, WriteAdmission::Unavailable);
		return 0;
	}

	// Taking the entry makes application delivery exclusive with expiry and shutdown.
	Finish claim(quint64 id) noexcept {
		std::lock_guard guard(_mutex);
		auto found = _pending.extract(id);
		return found.empty() ? Finish() : std::move(found.mapped());
	}

	void decide(quint64 id, WriteAdmission admission) noexcept {
		call(claim(id), admission);
	}

	void close() noexcept {
		std::map<quint64, Finish> abandoned;
		{
			std::lock_guard guard(_mutex);
			_closed = true;
			abandoned.swap(_pending);
		}
		for (const auto &[id, finish] : abandoned) call(finish, WriteAdmission::Unavailable);
	}

private:
	// A callback may lose its native context during shutdown. Drain the other
	// tickets even if a native response throws.
	static void call(const Finish &finish, WriteAdmission admission) noexcept {
		try { finish(admission); } catch (...) {}
	}

	std::mutex _mutex;
	std::map<quint64, Finish> _pending;
	quint64 _next = 0;
	bool _closed = false;
};

} // namespace WinBitchat
