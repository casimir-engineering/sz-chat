#include "WinUpdatePieces.h"

#include <QtCore/QTimer>
#include <QtCore/QtEndian>

#include <algorithm>
#include <limits>
#include <set>

namespace {

constexpr auto kPiece = qint64(4) * 1024 * 1024;
constexpr auto kNever = std::numeric_limits<double>::infinity();

double speed(qint64 bytes, qint64 milliseconds) {
	return bytes * 1000. / std::max(milliseconds, qint64(1));
}

}

WinUpdatePieces::WinUpdatePieces(QNetworkAccessManager *network, const QString &file, const QString &list, qint64 size)
: _network(network)
, _file(file)
, _list(list)
, _size(size) {
}

WinUpdatePieces::~WinUpdatePieces() {
	for (auto &[id, request] : _requests) drop(request);
}

bool WinUpdatePieces::open() {
	const auto mode = QIODevice::ReadWrite | QIODevice::Unbuffered;
	if (!_file.open(mode) || !_list.open(mode)) return false;
	const auto count = (_size + kPiece - 1) / kPiece;
	const auto saved = _list.readAll();
	_arrived.assign(count, 0);
	auto fits = saved.size() == count * 4 && _file.size() == _size;
	for (auto i = qint64(0); fits && i != count; ++i) {
		_arrived[i] = qFromLittleEndian<quint32>(saved.constData() + i * 4);
		fits = left(int(i)) >= 0;
	}
	if (fits) return true;
	_arrived.assign(count, 0);
	const auto empty = QByteArray(count * 4, '\0');
	return _list.resize(0) && _file.resize(0) && _file.resize(_size) && _list.seek(0) && _list.write(empty) == empty.size();
}

qint64 WinUpdatePieces::left(int piece) const {
	return std::min(kPiece, _size - piece * kPiece) - _arrived[piece];
}

qint64 WinUpdatePieces::total() const {
	auto result = qint64(0);
	for (const auto bytes : _arrived) result += bytes;
	return result;
}

WinUpdatePieces::Result WinUpdatePieces::run(
		const QList<Place> &places,
		Follow follow,
		std::function<bool()> stopped,
		std::function<void(int)> progress) {
	if (!open()) return Result::Storage;
	_follow = std::move(follow);
	_progress = std::move(progress);
	_before = total();
	_clock.start();
	for (const auto &place : places) {
		auto source = Source();
		source.place = place;
		_sources.push_back(source);
	}
	auto stopping = QTimer();
	QObject::connect(&stopping, &QTimer::timeout, &_loop, [&] { if (stopped()) finish(Result::Unavailable); });
	stopping.start(200);
	auto ticking = QTimer();
	QObject::connect(&ticking, &QTimer::timeout, &_loop, [&] { step(); });
	ticking.start(1000);
	step();
	if (!_result) _loop.exec();
	for (auto &[id, request] : _requests) drop(request);
	_requests.clear();
	_file.close();
	_list.close();
	return *_result;
}

void WinUpdatePieces::finish(Result result) {
	if (!_result) _result = result;
	_loop.quit();
}

// The first piece nobody is fetching. When there is none, the one with the longest wait, if this source would bring the
// rest of it sooner.
std::optional<int> WinUpdatePieces::next(int source) const {
	struct Wait {
		double seconds = kNever;
		bool mine = false;
	};
	auto taken = std::map<int, Wait>();
	const auto now = _clock.elapsed();
	for (const auto &[id, request] : _requests) {
		auto &wait = taken[request.piece];
		if (request.source == source) wait.mine = true;
		// Only just asked: by what its source did before, and left alone when that is unknown.
		auto rate = speed(request.bytes, now - request.began);
		if (now - request.began < 3000) rate = std::max(rate, _sources[request.source].rate.value_or(kNever));
		wait.seconds = std::min(wait.seconds, rate > 0 ? left(request.piece) / rate : kNever);
	}
	for (auto piece = 0; piece != int(_arrived.size()); ++piece) {
		if (left(piece) > 0 && !taken.contains(piece)) return piece;
	}
	auto result = std::optional<int>();
	auto longest = 3.;
	for (const auto &[piece, wait] : taken) {
		if (wait.mine || left(piece) <= 0 || wait.seconds <= longest) continue;
		const auto &rate = _sources[source].rate;
		if (rate && (*rate <= 0 || left(piece) / *rate >= wait.seconds)) continue;
		longest = wait.seconds;
		result = piece;
	}
	return result;
}

void WinUpdatePieces::step() {
	if (_result) return;
	const auto done = total();
	if (const auto percent = int(done * 100 / _size); percent > _shown) {
		_shown = percent;
		_progress(percent);
	}
	if (done == _size) return finish(_file.flush() ? Result::Whole : Result::Storage);
	for (auto round = 1; round != 3; ++round) {
		for (auto i = 0; i != int(_sources.size()); ++i) {
			auto &source = _sources[i];
			if (source.dropped || source.rest > _clock.elapsed() || source.busy >= std::min(round, source.most)) continue;
			const auto piece = next(i);
			if (!piece) continue;
			auto request = Request();
			request.source = i;
			request.piece = *piece;
			request.start = request.at = *piece * kPiece + _arrived[*piece];
			request.end = std::min((*piece + 1) * kPiece, _size);
			request.mirror = source.place.mirror;
			request.shortcut = !source.found.isEmpty();
			request.url = request.shortcut ? source.found : source.place.url;
			request.began = _clock.elapsed();
			++source.busy;
			const auto id = _number++;
			_requests.emplace(id, request);
			ask(id);
		}
	}
	if (_requests.empty() && std::all_of(_sources.begin(), _sources.end(), [](const Source &source) { return source.dropped; })) {
		finish((_refused && done == _before) ? Result::Unusable : Result::Unavailable);
	}
}

void WinUpdatePieces::ask(int id) {
	auto &request = _requests.at(id);
	auto asked = QNetworkRequest(request.url);
	asked.setHeader(QNetworkRequest::UserAgentHeader, QStringLiteral("SZChat-Updater"));
	asked.setAttribute(QNetworkRequest::CacheLoadControlAttribute, QNetworkRequest::AlwaysNetwork);
	asked.setAttribute(QNetworkRequest::CacheSaveControlAttribute, false);
	asked.setRawHeader("Accept-Encoding", "identity");
	asked.setRawHeader("Range", "bytes=" + QByteArray::number(request.start) + '-' + QByteArray::number(request.end - 1));
	asked.setTransferTimeout(10000);
	request.reply = _network->get(asked);
	QObject::connect(request.reply, &QNetworkReply::readyRead, &_loop, [=, this] { take(id); });
	QObject::connect(request.reply, &QNetworkReply::finished, &_loop, [=, this] { answered(id); });
}

// The bytes of a piece as they come. Two sources may be bringing the same one: what is there already stays.
void WinUpdatePieces::take(int id) {
	const auto i = _requests.find(id);
	if (_result || i == _requests.end()) return;
	auto &request = i->second;
	if (!request.good) {
		const auto status = request.reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
		const auto expected = "bytes " + QByteArray::number(request.start) + '-' + QByteArray::number(request.end - 1)
			+ '/' + QByteArray::number(_size);
		if (status != 206 && status != 200) return; // Its end says the rest.
		request.good = status == 206 && request.reply->rawHeader("Content-Range") == expected && request.reply->url() == request.url;
		if (!request.good) return end(id, End::Wrong);
	}
	auto data = request.reply->readAll();
	if (data.isEmpty()) return;
	if (request.at + data.size() > request.end) return end(id, End::Wrong);
	const auto piece = request.piece;
	const auto known = piece * kPiece + _arrived[piece];
	const auto after = request.at + data.size();
	if (after > known) {
		data.remove(0, known - request.at);
		const auto arrived = after - piece * kPiece;
		const auto noted = qToLittleEndian(quint32(arrived));
		if (!_file.seek(known) || _file.write(data) != data.size()
			|| !_list.seek(piece * 4) || _list.write(reinterpret_cast<const char*>(&noted), 4) != 4) return finish(Result::Storage);
		_arrived[piece] = arrived;
	}
	request.bytes += after - request.at;
	request.at = after;
	if (!left(piece)) end(id, End::Done);
}

void WinUpdatePieces::answered(int id) {
	const auto reply = _requests.at(id).reply;
	take(id);
	const auto i = _requests.find(id);
	// It may have been asked again, at another address.
	if (_result || i == _requests.end() || i->second.reply != reply) return;
	auto &request = i->second;
	const auto status = request.reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
	const auto moved = status == 301 || status == 302 || status == 303 || status == 307 || status == 308;
	if (moved && !request.mirror && !request.shortcut) {
		const auto next = request.hop < 4 ? _follow(request.url, request.reply->rawHeader("Location"), &request.pin) : QUrl();
		if (next.isEmpty()) return end(id, End::Wrong);
		drop(request);
		++request.hop;
		request.url = next;
		return ask(id);
	}
	end(id, (!status || status == 206) ? End::Broken : (status == 200 || status == 416) ? End::Wrong : End::Missing);
}

void WinUpdatePieces::end(int id, End how) {
	auto &request = _requests.at(id);
	auto &source = _sources[request.source];
	drop(request);
	if (request.shortcut && (how == End::Wrong || how == End::Missing)) {
		// GitHub's own address of the file is only good for a while.
		source.found.clear();
		request.shortcut = false;
		request.good = false;
		request.url = source.place.url;
		request.start = request.at = request.piece * kPiece + _arrived[request.piece];
		return ask(id);
	}
	const auto ended = request;
	_requests.erase(id);
	--source.busy;
	const auto rate = speed(ended.bytes, _clock.elapsed() - ended.began);
	switch (how) {
	case End::Done: {
		if (!source.place.mirror) source.found = ended.url;
		source.most = 2;
		source.failures = 0;
		source.rate = rate;
		auto others = std::vector<int>();
		for (const auto &[other, request] : _requests) if (request.piece == ended.piece) others.push_back(other);
		for (const auto other : others) end(other, End::Overtaken);
	} return step();
	case End::Overtaken: source.rate = rate; return;
	case End::Wrong: _refused = true; [[fallthrough]];
	case End::Missing: source.dropped = true; break;
	case End::Broken:
		// Requests that broke together are one failure.
		if (id <= source.lastFailure) break;
		source.found.clear();
		source.most = 1;
		source.lastFailure = _number - 1;
		source.rest = _clock.elapsed() + 1000;
		source.dropped = ++source.failures == 2;
		break;
	}
	step();
}

void WinUpdatePieces::drop(Request &request) {
	if (!request.reply) return;
	QObject::disconnect(request.reply, nullptr, &_loop, nullptr);
	request.reply->abort();
	request.reply->deleteLater();
	request.reply = nullptr;
}
