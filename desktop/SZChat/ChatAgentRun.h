#pragma once

#include <QtCore/QCoreApplication>
#include <QtCore/QMetaObject>
#include <QtCore/QString>
#include <QtCore/QTimer>

#include <coroutine>
#include <exception>
#include <functional>
#include <memory>
#include <optional>
#include <utility>

#ifdef Q_OS_WIN
// Windows' header makes "leave" a word of its own. Included here, so that no later include brings it back.
#include <excpt.h>
#undef leave
#endif

// What the Assistant’s work is written with: steps that wait for an answer and then simply go on in the next line.
namespace ChatAgent {

// The person stopped it.
struct Stopped {};
// The account or the window is gone. Nothing of it may be touched any more.
struct Gone {};
// Told to the model, so that it can correct its call. Never shown to the person.
struct Refusal {
	QString text;
};
// The library said no.
struct Refused {
	QString code;
};
// The model gave nothing to go on with. The person reads this.
struct NoAnswer {
	QString text;
	int status = 0;
};

// One piece of work, for as long as it takes. It ends by an exception out of the wait it is in.
class Run final {
public:
	void stop() {
		_stopped = true;
		if (!_shields) poke();
	}
	void leave() {
		_gone = true;
		poke();
	}
	[[nodiscard]] bool gone() const { return _gone; }
	[[nodiscard]] bool stopped() const { return _stopped; }
	void check() const {
		if (_gone) throw Gone();
		if (_stopped && !_shields) throw Stopped();
	}

	// What the person agreed to is finished, even if they stop the rest meanwhile.
	class Shield final {
	public:
		explicit Shield(std::shared_ptr<Run> run) : _run(std::move(run)) { ++_run->_shields; }
		~Shield() { --_run->_shields; }
		Shield(const Shield &) = delete;
		Shield &operator=(const Shield &) = delete;

	private:
		std::shared_ptr<Run> _run;

	};

	std::function<void()> wake; // Ends the wait it is in.

private:
	void poke() {
		if (const auto end = std::exchange(wake, nullptr)) end();
	}

	bool _stopped = false, _gone = false;
	int _shields = 0;

};
using RunPtr = std::shared_ptr<Run>;

// Waits until `start` has called what it was given. After `most` milliseconds `late` is the answer.
template <typename T>
class Wait final {
public:
	using Done = std::function<void(T)>;
	using Start = std::function<void(Done)>;

	Wait(RunPtr run, Start start, int most = 0, std::optional<T> late = std::nullopt)
	: _run(std::move(run))
	, _start(std::move(start))
	, _late(std::move(late))
	, _most(most) {
	}

	bool await_ready() const {
		_run->check();
		return false;
	}
	void await_suspend(std::coroutine_handle<> handle) {
		const auto state = std::make_shared<State>();
		state->handle = handle;
		_state = state;
		_run->wake = [state] { state->settle(std::nullopt); };
		// Nothing here may be needed after this: the answer can come at once.
		const auto start = std::move(_start);
		if (_most > 0) QTimer::singleShot(_most, qApp, [state, late = _late] { state->settle(late); });
		start([state](T value) { state->settle(std::move(value)); });
	}
	T await_resume() {
		_run->wake = nullptr;
		_run->check();
		if (!_state->value) throw Stopped();
		return std::move(*_state->value);
	}

private:
	struct State {
		std::coroutine_handle<> handle;
		std::optional<T> value;
		bool settled = false;

		void settle(std::optional<T> with) {
			if (std::exchange(settled, true)) return;
			value = std::move(with);
			QMetaObject::invokeMethod(qApp, [handle = handle] { handle.resume(); }, Qt::QueuedConnection);
		}
	};
	RunPtr _run;
	Start _start;
	std::optional<T> _late;
	int _most = 0;
	std::shared_ptr<State> _state;

};

template <typename T>
class Task;

namespace details {

struct PromiseBase {
	struct Final {
		bool await_ready() const noexcept { return false; }
		template <typename Promise>
		std::coroutine_handle<> await_suspend(std::coroutine_handle<Promise> handle) const noexcept {
			const auto next = handle.promise().next;
			return next ? next : std::coroutine_handle<>(std::noop_coroutine());
		}
		void await_resume() const noexcept {}
	};

	std::suspend_always initial_suspend() const noexcept { return {}; }
	Final final_suspend() const noexcept { return {}; }
	void unhandled_exception() { failure = std::current_exception(); }

	std::coroutine_handle<> next;
	std::exception_ptr failure;
};

template <typename T>
struct Promise final : PromiseBase {
	Task<T> get_return_object();
	void return_value(T with) { value = std::move(with); }
	T take() {
		if (failure) std::rethrow_exception(failure);
		return std::move(*value);
	}

	std::optional<T> value;
};

template <>
struct Promise<void> final : PromiseBase {
	Task<void> get_return_object();
	void return_void() {}
	void take() {
		if (failure) std::rethrow_exception(failure);
	}
};

}

// Starts when it is waited for.
template <typename T = void>
class [[nodiscard]] Task final {
public:
	using promise_type = details::Promise<T>;
	using Handle = std::coroutine_handle<promise_type>;

	explicit Task(Handle handle) : _handle(handle) {}
	Task(Task &&other) noexcept : _handle(std::exchange(other._handle, nullptr)) {}
	Task &operator=(Task &&) = delete;
	~Task() {
		if (_handle) _handle.destroy();
	}

	bool await_ready() const noexcept { return false; }
	std::coroutine_handle<> await_suspend(std::coroutine_handle<> next) {
		_handle.promise().next = next;
		return _handle;
	}
	T await_resume() { return _handle.promise().take(); }

private:
	Handle _handle;

};

template <typename T>
Task<T> details::Promise<T>::get_return_object() {
	return Task<T>(std::coroutine_handle<Promise<T>>::from_promise(*this));
}

inline Task<void> details::Promise<void>::get_return_object() {
	return Task<void>(std::coroutine_handle<Promise<void>>::from_promise(*this));
}

// The outermost one. It runs by itself and catches everything.
struct Detached final {
	struct promise_type {
		Detached get_return_object() const { return {}; }
		std::suspend_never initial_suspend() const noexcept { return {}; }
		std::suspend_never final_suspend() const noexcept { return {}; }
		void return_void() const {}
		void unhandled_exception() const { std::terminate(); }
	};
};

}
