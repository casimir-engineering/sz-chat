#include "LinuxCoded.h"

#include <QtCore/QFile>

#include <algorithm>
#include <memory>

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/channel_layout.h>
#include <libswresample/swresample.h>
}

namespace LinuxCoded {
namespace {

struct Free {
	void operator()(AVCodecContext *one) const { avcodec_free_context(&one); }
	void operator()(AVPacket *one) const { av_packet_free(&one); }
	void operator()(AVFrame *one) const { av_frame_free(&one); }
	void operator()(SwrContext *one) const { swr_free(&one); }
};
template <typename Type>
using Owned = std::unique_ptr<Type, Free>;

constexpr auto kLongest = size_t(48000) * 60 * 60 * 3;

struct Input {
	~Input() { avformat_close_input(&file); }
	AVFormatContext *file = nullptr;
};

struct Output {
	~Output() {
		if (file && file->pb) avio_closep(&file->pb);
		avformat_free_context(file);
	}
	AVFormatContext *file = nullptr;
};

}

Sound read(const QString &path) {
	// What a file says it leads to is never followed.
	const auto name = "file:" + QFile::encodeName(path);
	auto input = Input();
	const AVCodec *codec = nullptr;
	if (avformat_open_input(&input.file, name.constData(), nullptr, nullptr) < 0
		|| avformat_find_stream_info(input.file, nullptr) < 0) return {};
	const auto stream = av_find_best_stream(input.file, AVMEDIA_TYPE_AUDIO, -1, -1, &codec, 0);
	if (stream < 0 || !codec) return {};
	const auto coder = Owned<AVCodecContext>(avcodec_alloc_context3(codec));
	const auto packet = Owned<AVPacket>(av_packet_alloc());
	const auto frame = Owned<AVFrame>(av_frame_alloc());
	if (!coder || !packet || !frame
		|| avcodec_parameters_to_context(coder.get(), input.file->streams[stream]->codecpar) < 0
		|| avcodec_open2(coder.get(), codec, nullptr) < 0) return {};
	auto result = Sound();
	auto change = Owned<SwrContext>();
	auto layout = AVChannelLayout();
	auto format = AV_SAMPLE_FMT_NONE;
	const auto take = [&] {
		while (avcodec_receive_frame(coder.get(), frame.get()) >= 0) {
			if (frame->sample_rate <= 0 || frame->ch_layout.nb_channels < 1) return false;
			if (!result.rate) result.rate = frame->sample_rate;
			if (frame->sample_rate != result.rate) return false;
			if (!change || format != frame->format || av_channel_layout_compare(&layout, &frame->ch_layout)) {
				const int first[64] = { 0 };
				const auto one = AVChannelLayout(AV_CHANNEL_LAYOUT_MONO);
				SwrContext *made = nullptr;
				if (swr_alloc_set_opts2(&made, &one, AV_SAMPLE_FMT_S16, result.rate, &frame->ch_layout,
						AVSampleFormat(frame->format), frame->sample_rate, 0, nullptr) < 0) return false;
				change.reset(made);
				if (swr_set_channel_mapping(made, first) < 0 || swr_init(made) < 0) return false;
				format = AVSampleFormat(frame->format);
				av_channel_layout_uninit(&layout);
				av_channel_layout_copy(&layout, &frame->ch_layout);
			}
			const auto before = result.samples.size();
			if (before > kLongest) return false;
			result.samples.resize(before + size_t(frame->nb_samples) + 64);
			auto to = reinterpret_cast<uint8_t*>(result.samples.data() + before);
			const auto count = swr_convert(change.get(), &to, frame->nb_samples + 64,
				const_cast<const uint8_t**>(frame->extended_data), frame->nb_samples);
			if (count < 0) return false;
			result.samples.resize(before + size_t(count));
		}
		return true;
	};
	auto good = true;
	while (good && av_read_frame(input.file, packet.get()) >= 0) {
		if (packet->stream_index == stream && avcodec_send_packet(coder.get(), packet.get()) >= 0) good = take();
		av_packet_unref(packet.get());
	}
	if (good && avcodec_send_packet(coder.get(), nullptr) >= 0) good = take();
	av_channel_layout_uninit(&layout);
	return good && result.rate ? result : Sound();
}

bool write(const std::vector<qint16> &samples, int rate, const QString &to) {
	const auto name = "file:" + QFile::encodeName(to);
	auto output = Output();
	const auto codec = avcodec_find_encoder(AV_CODEC_ID_AAC);
	if (!codec || avformat_alloc_output_context2(&output.file, nullptr, "ipod", name.constData()) < 0) return false;
	const auto stream = avformat_new_stream(output.file, nullptr);
	const auto coder = Owned<AVCodecContext>(avcodec_alloc_context3(codec));
	const auto packet = Owned<AVPacket>(av_packet_alloc());
	const auto frame = Owned<AVFrame>(av_frame_alloc());
	if (!stream || !coder || !packet || !frame) return false;
	coder->sample_fmt = AV_SAMPLE_FMT_FLTP;
	coder->sample_rate = rate;
	coder->ch_layout = AVChannelLayout(AV_CHANNEL_LAYOUT_MONO);
	coder->bit_rate = 64000;
	coder->time_base = { 1, rate };
	if (output.file->oformat->flags & AVFMT_GLOBALHEADER) coder->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
	if (avcodec_open2(coder.get(), codec, nullptr) < 0
		|| avcodec_parameters_from_context(stream->codecpar, coder.get()) < 0) return false;
	stream->time_base = coder->time_base;
	if (avio_open(&output.file->pb, name.constData(), AVIO_FLAG_WRITE) < 0
		|| avformat_write_header(output.file, nullptr) < 0) return false;
	const auto give = [&](const AVFrame *what) {
		if (avcodec_send_frame(coder.get(), what) < 0) return false;
		while (true) {
			const auto got = avcodec_receive_packet(coder.get(), packet.get());
			if (got == AVERROR(EAGAIN) || got == AVERROR_EOF) return true;
			if (got < 0) return false;
			av_packet_rescale_ts(packet.get(), coder->time_base, stream->time_base);
			packet->stream_index = stream->index;
			if (av_interleaved_write_frame(output.file, packet.get()) < 0) return false;
		}
	};
	const auto part = size_t(coder->frame_size);
	for (auto at = size_t(); at < samples.size(); at += part) {
		const auto count = std::min(part, samples.size() - at);
		av_frame_unref(frame.get());
		frame->nb_samples = int(count);
		frame->format = coder->sample_fmt;
		frame->sample_rate = rate;
		frame->pts = int64_t(at);
		if (av_channel_layout_copy(&frame->ch_layout, &coder->ch_layout) < 0 || av_frame_get_buffer(frame.get(), 0) < 0) return false;
		const auto floats = reinterpret_cast<float*>(frame->data[0]);
		for (auto i = size_t(); i != count; ++i) floats[i] = samples[at + i] / 32768.f;
		if (!give(frame.get())) return false;
	}
	return give(nullptr) && av_write_trailer(output.file) >= 0;
}

}
