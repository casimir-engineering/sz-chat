#include "WinBitchatRadio.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QtLogging>

#include <utility>

namespace {

using WinBitchat::Availability;

void check(bool value, const char *reason) {
	if (!value) qFatal("%s", reason);
}

class Fake final : public WinBitchat::Backend {
public:
	Availability availability() const noexcept override { return status; }

	void start(WinBitchat::Session request) override {
		++starts;
		session = std::move(request);
	}

	void stop() noexcept override {
		++stops;
		if (session.count) session.count(12);
	}

	void send(QByteArray first, QByteArray second, ChatBitchat::Sent done) override {
		++sends;
		announcement = std::move(first);
		outgoing = std::move(second);
		complete = std::move(done);
	}

	Availability status = Availability::Unknown;
	WinBitchat::Session session;
	QByteArray announcement;
	QByteArray outgoing;
	ChatBitchat::Sent complete;
	int starts = 0;
	int stops = 0;
	int sends = 0;
};

void test() {
	const auto missing = WinBitchat::MakeRadio({});
	check(!missing.start, "missing backend must not offer Join");

	auto backend = std::make_unique<Fake>();
	const auto fake = backend.get();
	const auto radio = WinBitchat::MakeRadio(std::move(backend));
	bool active = false;
	int received = 0;
	int count = 0;
	int finished = 0;
	bool accepted = false;
	QString problem;
	ChatBitchat::Packet refreshResult;
	const auto initial = QByteArray(32, 'A');
	const auto refreshed = QByteArray(48, 'B');
	const auto outgoing = QByteArray(76, 'C');
	const auto start = [&] {
		radio.start(
			initial,
			[&](ChatBitchat::Packet done) { refreshResult = std::move(done); },
			[&] { return active; },
			[&](QByteArray) { ++received; },
			[&](int peers) { count = peers; },
			[&](QString reason) { problem = std::move(reason); }
		);
	};
	const auto sent = [&](bool success) { ++finished; accepted = success; };
	check(radio.mayRequest() && fake->starts == 0, "availability must not start radio");
	start();
	check(fake->starts == 0, "inactive tab must not start radio");

	active = true;
	fake->status = Availability::PermissionDenied;
	check(!radio.mayRequest(), "denied permission must disable Join");
	start();
	check(fake->starts == 0 && !problem.isEmpty(), "denied permission must report unavailable");
	const auto permissionMessage = std::exchange(problem, {});
	fake->status = Availability::PoweredOff;
	check(!radio.mayRequest(), "powered-off radio must disable Join");
	start();
	check(fake->starts == 0 && !problem.isEmpty() && problem != permissionMessage, "powered-off reason");
	fake->status = Availability::Unsupported;
	check(!radio.mayRequest(), "unsupported radio must disable Join");
	start();
	check(fake->starts == 0 && !problem.isEmpty(), "unsupported reason");

	problem.clear();
	fake->status = Availability::Ready;
	start();
	check(fake->starts == 1 && fake->session.active() && fake->session.announcement == initial && problem.isEmpty(),
		"explicit foreground Join starts with the helper announcement");
	fake->session.receive(QByteArray(21, 'x'));
	fake->session.receive(QByteArray(513, 'x'));
	fake->session.receive(outgoing);
	fake->session.count(17);
	check(received == 1 && count == 16, "receive bounds or peer count");

	QByteArray newPeer;
	fake->session.refresh([&](QByteArray announcement) { newPeer = std::move(announcement); });
	check(bool(refreshResult), "new link did not request an announcement");
	std::exchange(refreshResult, {})(refreshed);
	check(newPeer == refreshed, "new link did not obtain the current announcement");

	radio.send(outgoing, sent);
	check(bool(refreshResult) && fake->sends == 0 && finished == 0, "message must wait for announcement");
	auto reply = std::exchange(refreshResult, {});
	reply(refreshed);
	reply(refreshed);
	check(fake->sends == 1 && fake->announcement == refreshed && fake->outgoing == outgoing && finished == 0,
		"ordered pair offered twice or accepted before native handoff");
	fake->complete(true);
	fake->complete(true);
	check(finished == 1 && accepted, "local acceptance callback must be one shot");

	radio.send(outgoing, sent);
	std::exchange(refreshResult, {})({});
	check(finished == 2 && !accepted && fake->sends == 1, "missing announcement must preserve draft");
	radio.send(outgoing, sent);
	std::exchange(refreshResult, {})(refreshed);
	fake->complete(false);
	check(finished == 3 && !accepted && fake->sends == 2, "no handoff must preserve draft");

	radio.send(outgoing, sent);
	std::exchange(refreshResult, {})(refreshed);
	const auto oldCompletion = fake->complete;
	const auto stale = fake->session;
	fake->session.failed(Availability::PermissionDenied);
	check(fake->stops == 1 && !stale.active() && !problem.isEmpty() && count == 16, "permission loss must stop");
	radio.stop();
	check(fake->stops == 1, "stop must be idempotent");

	problem.clear();
	start();
	check(fake->starts == 2 && fake->session.active(), "explicit rejoin must create a fresh session");
	stale.receive(outgoing);
	stale.count(7);
	stale.failed(Availability::Unavailable);
	oldCompletion(true);
	stale.refresh([&](QByteArray announcement) { newPeer = std::move(announcement); });
	check(received == 1 && count == 16 && finished == 3 && problem.isEmpty() && newPeer.isEmpty(),
		"old events escaped into the new foreground session");

	active = false;
	check(!fake->session.active(), "native context must close as soon as the tab leaves");
	fake->session.receive(outgoing);
	radio.send(outgoing, sent);
	check(received == 1 && finished == 4 && !accepted && fake->sends == 3, "inactive tab accepted traffic");
	radio.stop();
	check(fake->stops == 2, "native resources must stop on leave");
}

} // namespace

int main(int argc, char **argv) {
	QCoreApplication app(argc, argv);
	test();
	return 0;
}
