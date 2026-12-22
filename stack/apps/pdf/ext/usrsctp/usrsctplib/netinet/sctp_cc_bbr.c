/*-
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * Shenzhen Friends: BBR congestion control for usrsctp (SCTP_CC_BBR), selected through the pluggable congestion
 * control framework of sctp_cc_functions.c. Licensed like the rest of usrsctp (LICENSE.md).
 *
 * BBRv1 as described in "BBR: Congestion-Based Congestion Control" (Cardwell et al., ACM Queue 2016) and the IETF
 * draft draft-cardwell-iccrg-bbr-congestion-control-00, following Linux's tcp_bbr.c for the details: a windowed
 * maximum of the delivery rate over 10 round trips, a 10 s windowed minimum of the round-trip time, the STARTUP,
 * DRAIN, PROBE_BW (eight-phase gain cycle) and PROBE_RTT states, a congestion window of twice the estimated
 * bandwidth-delay product, packet conservation for the first round of a fast recovery, and pacing.
 *
 * Per destination (struct sctp_bbr in struct sctp_nets). Sender-side only: nothing on the wire changes, so any SCTP
 * peer, whatever its own congestion control, interoperates.
 *
 * Where it differs from Linux, and why:
 * - Rate samples come from DATA chunks: each (re)transmitted chunk is stamped with the delivered count and times
 *   (sctp_cwnd_chunk_sent, a hook this change adds), and each chunk a SACK acknowledges, by cumulative or gap ack,
 *   is a delivery (sctp_cwnd_update_tsn_acknowledged). The SACK's newest such chunk gives the rate sample.
 * - Losses are what SCTP marks for fast retransmit. SCTP strikes chunks after the SACK's cwnd update, so a loss is
 *   handled in sctp_cwnd_update_after_fr and reaches the model's cycle-phase check on the next SACK.
 * - Recovery and loss end when every TSN outstanding when they began is acknowledged (Linux's high_seq).
 * - After a T3 timeout the window drops to 4 packets, as BBR's minimum, not 1; and the first SACK that then
 *   acknowledges new data restores the window from before the timeout, rather than the end of the loss episode.
 *   Why: SCTP has no RACK or tail-loss probe, so a lost retransmission is only found by T3; on a path with a few
 *   percent of random loss that happens every second or so, and Linux's rule would keep the window collapsed. The
 *   acknowledgement proves the path is alive; pacing at the bandwidth estimate keeps the restored window from
 *   bursting. The same acknowledgement ends the timer's backoff (the RTO is again srtt + 4 rttvar): usrsctp keeps
 *   the doubled RTO until a chunk sent only once is acknowledged (Karn), and after a T3 every chunk outstanding is a
 *   retransmission, so each later loss of the tail waited out the backed-off RTO, up to 10 s. Linux clears the
 *   backoff on such an acknowledgement too (timestamps give it a round trip even for a retransmission). And its
 *   delivery-rate sample is dropped: it takes in all the receiver reported over the episode against one round trip.
 * - PROBE_RTT holds the window to half the bandwidth-delay product (at least 4 packets), as BBRv2 and v3 do, not to
 *   4 packets: BBRv1's 4 packets for 200 ms every 10 s cost about 2 % of a short path's throughput.
 * - The long-term (policer) bandwidth model is Linux's, with longer intervals: a sampling interval is at least 4
 *   round trips and 1 s (at most 4 s, not 16 round trips), and two lossy intervals within 1/4 of each other, not 1/8,
 *   give the policed rate. Measured through a VPN that lets bursts of a few hundred milliseconds through at several
 *   times its rate and then drops whole bursts, intervals of a few round trips swung from a tenth to four times the
 *   rate the path sustains, so Linux's intervals sampled single bursts; one of a second or more spans several. The
 *   acknowledgement-aggregation allowance Linux added in 2019 is here: Wi-Fi acknowledges in bursts, and without it
 *   the window, twice a bandwidth-delay product measured over a few milliseconds, empties between bursts and the
 *   estimate spirals down.
 * - Pacing: usrsctp has no pacer. Pacing here is a token bucket: net->cwnd, which every send path checks, is held to
 *   what is in flight plus the bytes pacing allows by now, and a per-destination timer (SCTP_TIMER_TYPE_PACING) comes
 *   back when the next packet may go. usrsctp's timer thread wakes every 10 ms, so the bucket holds up to 15 ms of
 *   the pacing rate; bursts are at most that long instead of a whole window. Fast retransmissions bypass net->cwnd in
 *   usrsctp and so are not paced (they are few).
 * - The max-burst rule (sctp_cwnd_update_after_output) does nothing: pacing does its job.
 * - ECN and PKTDROP are ignored, as BBRv1 ignores ECN (libdatachannel turns ECN off).
 */

#include <netinet/sctp_os.h>
#include <netinet/sctp_var.h>
#include <netinet/sctp_sysctl.h>
#include <netinet/sctp_pcb.h>
#include <netinet/sctp_header.h>
#include <netinet/sctputil.h>
#include <netinet/sctp_output.h>
#include <netinet/sctp_input.h>
#include <netinet/sctp_indata.h>
#include <netinet/sctp_uio.h>
#include <netinet/sctp_timer.h>
#include <netinet/sctp_cc_bbr.h>
#if !defined(_WIN32)
#include <time.h>
#endif

#define BBR_UNIT 256                                  /* gains are in 1/256 */
#define BBR_HIGH_GAIN (BBR_UNIT * 2885 / 1000 + 1)    /* 2/ln(2): doubles the delivery rate each round */
#define BBR_DRAIN_GAIN (BBR_UNIT * 1000 / 2885)       /* its inverse, to drain STARTUP's queue */
#define BBR_CWND_GAIN (BBR_UNIT * 2)
#define BBR_CYCLE_LEN 8
#define BBR_BW_ROUNDS (BBR_CYCLE_LEN + 2)             /* the bandwidth filter's window, in round trips */
#define BBR_MIN_RTT_WIN_US 10000000ULL
#define BBR_PROBE_RTT_US 200000ULL
#define BBR_FULL_BW_THRESH (BBR_UNIT * 5 / 4)         /* the pipe is full once a round grows the rate < 25 % ... */
#define BBR_FULL_BW_CNT 3                             /* ... three rounds in a row */
#define BBR_MIN_CWND_PKTS 4
#define BBR_PROBE_RTT_CWND_GAIN (BBR_UNIT / 2)        /* BBRv2/v3's PROBE_RTT window: half the BDP */
#define BBR_QUANTA_PKTS 3                             /* Linux's quantization budget, in packets */
#define BBR_PACING_MARGIN_PCT 99                      /* pace 1 % below the estimate, so queues drain */
#define BBR_PACE_BURST_US 15000ULL                    /* the token bucket: 15 ms of the pacing rate */
#define BBR_EXTRA_ACKED_WIN_ROUNDS 5                  /* the aggregation filter's window, in round trips (x2) */
#define BBR_EXTRA_ACKED_MAX_US 100000ULL              /* the allowance is at most 100 ms of the estimate */
#define BBR_LT_INTVL_MIN_RTTS 4                       /* a long-term sampling interval: 4 round trips ... */
#define BBR_LT_INTVL_MIN_US 1000000ULL                /* ... and 1 s at least, 4 s at most */
#define BBR_LT_INTVL_MAX_US 4000000ULL
#define BBR_LT_LOSS_THRESH 50                         /* ... is policed at 50/256 (20 %) of its bytes lost */
#define BBR_LT_BW_RATIO (BBR_UNIT / 4)                /* two intervals within 1/4 of each other ... */
#define BBR_LT_BW_DIFF 500ULL                         /* ... or 4 kbit/s give the policed rate */
#define BBR_LT_BW_MAX_RTTS 48                         /* which is used for 48 round trips, then probed again */
#define BBR_NO_RTT (~(uint64_t)0)

enum { BBR_STARTUP, BBR_DRAIN, BBR_PROBE_BW, BBR_PROBE_RTT };
enum { BBR_OPEN, BBR_RECOVERY, BBR_LOSS };

static const uint16_t bbr_pacing_gain[BBR_CYCLE_LEN] = {
	BBR_UNIT * 5 / 4, BBR_UNIT * 3 / 4, BBR_UNIT, BBR_UNIT, BBR_UNIT, BBR_UNIT, BBR_UNIT, BBR_UNIT
};

/* Microseconds of a monotonic clock (usrsctp's own time is the wall clock, which may jump). */
static uint64_t
bbr_now_us(void)
{
#if defined(_WIN32)
	static LARGE_INTEGER frequency;
	LARGE_INTEGER counter;

	if (frequency.QuadPart == 0) {
		QueryPerformanceFrequency(&frequency);
	}
	QueryPerformanceCounter(&counter);
	return ((uint64_t)(counter.QuadPart / frequency.QuadPart) * 1000000 +
	        (uint64_t)(counter.QuadPart % frequency.QuadPart) * 1000000 / (uint64_t)frequency.QuadPart);
#else
	struct timespec ts;

	(void)clock_gettime(CLOCK_MONOTONIC, &ts);
	return ((uint64_t)ts.tv_sec * 1000000 + (uint64_t)ts.tv_nsec / 1000);
#endif
}

static uint32_t
bbr_pkts(struct sctp_nets *net, uint32_t n)
{
	return (n * net->mtu);
}

/* Data still to go out: queued in streams or on the send queue, or marked for retransmission. */
static int
bbr_has_unsent(struct sctp_tcb *stcb)
{
	struct sctp_association *asoc = &stcb->asoc;

	return (!TAILQ_EMPTY(&asoc->send_queue) ||
	        (asoc->sent_queue_retran_cnt > 0) ||
	        !asoc->ss_functions.sctp_ss_is_empty(stcb, asoc));
}

/* The highest TSN sent so far: a recovery started now ends once it is acknowledged. */
static uint32_t
bbr_highest_sent_tsn(struct sctp_tcb *stcb)
{
	struct sctp_tmit_chunk *last;

	last = TAILQ_LAST(&stcb->asoc.sent_queue, sctpchunk_listhead);
	return (last != NULL ? last->rec.data.tsn : stcb->asoc.sending_seq - 1);
}

/* --- The bandwidth filter: Linux's minmax running maximum, with round trips for time. --- */

static void
bbr_bw_reset(struct sctp_bbr *b, uint64_t t, uint64_t v)
{
	int i;

	for (i = 0; i < 3; i++) {
		b->bw[i] = v;
		b->bw_round[i] = t;
	}
}

static void
bbr_bw_update(struct sctp_bbr *b, uint64_t t, uint64_t v)
{
	uint64_t dt;

	if ((v >= b->bw[0]) || (t - b->bw_round[2] > BBR_BW_ROUNDS)) {
		bbr_bw_reset(b, t, v);
		return;
	}
	if (v >= b->bw[1]) {
		b->bw[2] = b->bw[1] = v;
		b->bw_round[2] = b->bw_round[1] = t;
	} else if (v >= b->bw[2]) {
		b->bw[2] = v;
		b->bw_round[2] = t;
	}
	dt = t - b->bw_round[0];
	if (dt > BBR_BW_ROUNDS) {
		b->bw[0] = b->bw[1]; b->bw_round[0] = b->bw_round[1];
		b->bw[1] = b->bw[2]; b->bw_round[1] = b->bw_round[2];
		b->bw[2] = v; b->bw_round[2] = t;
		if (t - b->bw_round[0] > BBR_BW_ROUNDS) {
			b->bw[0] = b->bw[1]; b->bw_round[0] = b->bw_round[1];
			b->bw[1] = b->bw[2]; b->bw_round[1] = b->bw_round[2];
			b->bw[2] = v; b->bw_round[2] = t;
		}
	} else if ((b->bw_round[1] == b->bw_round[0]) && (dt > BBR_BW_ROUNDS / 4)) {
		b->bw[2] = b->bw[1] = v;
		b->bw_round[2] = b->bw_round[1] = t;
	} else if ((b->bw_round[2] == b->bw_round[1]) && (dt > BBR_BW_ROUNDS / 2)) {
		b->bw[2] = v;
		b->bw_round[2] = t;
	}
}

static uint64_t
bbr_max_bw(const struct sctp_bbr *b)
{
	return (b->bw[0]);
}

/* The estimate pacing and the window follow: the policed rate once one is found, else the windowed maximum. */
static uint64_t
bbr_bw(const struct sctp_bbr *b)
{
	return (b->lt_use_bw ? b->lt_bw : bbr_max_bw(b));
}

/* --- The model's targets --- */

static uint64_t
bbr_bdp(struct sctp_nets *net, uint64_t bw, uint32_t gain)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	if ((b->min_rtt_us == BBR_NO_RTT) || (bw == 0)) {
		/* Nothing measured yet: Linux's initial window. */
		return (bbr_pkts(net, 10));
	}
	return (bw * b->min_rtt_us / 1000000 * gain / BBR_UNIT);
}

/* What to keep in flight at a gain: the bandwidth-delay product, plus room for the send quanta, plus two packets more
 * while probing for bandwidth. Also the cwnd target. */
static uint64_t
bbr_inflight(struct sctp_nets *net, uint64_t bw, uint32_t gain)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t inflight;

	inflight = bbr_bdp(net, bw, gain) + bbr_pkts(net, BBR_QUANTA_PKTS);
	if ((b->mode == BBR_PROBE_BW) && (b->cycle_idx == 0)) {
		inflight += bbr_pkts(net, 2);
	}
	return (inflight);
}

static uint64_t
bbr_rate(uint64_t bw, uint32_t gain)
{
	return (bw * gain / BBR_UNIT * BBR_PACING_MARGIN_PCT / 100);
}

static void
bbr_init_pacing_rate(struct sctp_nets *net, uint64_t rtt_us)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	if (rtt_us == 0) {
		rtt_us = 1000;
	}
	b->pacing_rate = bbr_rate((uint64_t)b->cwnd * 1000000 / rtt_us, BBR_HIGH_GAIN);
}

static void
bbr_set_pacing_rate(struct sctp_nets *net, uint64_t bw, uint32_t gain)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t rate;

	if (bw == 0) {
		return;
	}
	rate = bbr_rate(bw, gain);
	/* In STARTUP the rate only grows, until the model has the pipe's measure. */
	if (b->full_bw_reached || (rate > b->pacing_rate)) {
		b->pacing_rate = rate;
	}
}

static void
bbr_save_cwnd(struct sctp_bbr *b)
{
	if ((b->ca_state == BBR_OPEN) && (b->mode != BBR_PROBE_RTT)) {
		b->prior_cwnd = b->cwnd;
	} else if (b->cwnd > b->prior_cwnd) {
		b->prior_cwnd = b->cwnd;
	}
}

/* PROBE_RTT's window: half the bandwidth-delay product, at least BBR's 4 packets. */
static uint64_t
bbr_probe_rtt_cwnd(struct sctp_nets *net)
{
	uint64_t cwnd = bbr_bdp(net, bbr_bw(&net->cc_mod.bbr), BBR_PROBE_RTT_CWND_GAIN);

	return (cwnd > bbr_pkts(net, BBR_MIN_CWND_PKTS) ? cwnd : bbr_pkts(net, BBR_MIN_CWND_PKTS));
}

/* --- The state machine --- */

static void
bbr_reset_startup(struct sctp_bbr *b)
{
	b->mode = BBR_STARTUP;
}

static void
bbr_advance_cycle_phase(struct sctp_bbr *b, uint64_t now)
{
	b->cycle_idx = (b->cycle_idx + 1) % BBR_CYCLE_LEN;
	b->cycle_stamp_us = now;
}

static void
bbr_reset_probe_bw(struct sctp_nets *net, uint64_t now)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint32_t r;

	b->mode = BBR_PROBE_BW;
	/* A random phase other than the one that drains, as Linux: flows sharing a path do not probe in step. */
	r = (uint32_t)((now >> 3) ^ (uint64_t)(uintptr_t)net) % (BBR_CYCLE_LEN - 1);
	b->cycle_idx = (uint8_t)(BBR_CYCLE_LEN - 1 - r);
	bbr_advance_cycle_phase(b, now);
}

static void
bbr_reset_mode(struct sctp_nets *net, uint64_t now)
{
	if (!net->cc_mod.bbr.full_bw_reached) {
		bbr_reset_startup(&net->cc_mod.bbr);
	} else {
		bbr_reset_probe_bw(net, now);
	}
}

/* --- The long-term (policer) model: Linux's bbr_lt_bw_sampling --- */

static void
bbr_reset_lt_bw_sampling_interval(struct sctp_bbr *b)
{
	b->lt_last_stamp_us = b->delivered_us;
	b->lt_last_delivered = b->delivered;
	b->lt_last_lost = b->lost;
	b->lt_rtt_cnt = 0;
}

static void
bbr_reset_lt_bw_sampling(struct sctp_bbr *b)
{
	b->lt_bw = 0;
	b->lt_use_bw = 0;
	b->lt_is_sampling = 0;
	bbr_reset_lt_bw_sampling_interval(b);
}

/* An interval with heavy loss ended at rate bw: two in a row at about the same rate are a policer's. */
static void
bbr_lt_bw_interval_done(struct sctp_bbr *b, uint64_t bw)
{
	uint64_t diff;

	if (b->lt_bw > 0) {
		diff = bw > b->lt_bw ? bw - b->lt_bw : b->lt_bw - bw;
		if ((diff * BBR_UNIT <= BBR_LT_BW_RATIO * b->lt_bw) || (diff <= BBR_LT_BW_DIFF)) {
			b->lt_bw = (bw + b->lt_bw) / 2;
			b->lt_use_bw = 1;
			b->pacing_gain = BBR_UNIT;
			b->lt_rtt_cnt = 0;
			/* The pipe's measure is known: no more STARTUP. */
			b->full_bw_reached = 1;
			return;
		}
	}
	b->lt_bw = bw;
	bbr_reset_lt_bw_sampling_interval(b);
}

/* lost: this acknowledgement (or a T3) found chunks lost. */
static void
bbr_lt_bw_sampling(struct sctp_nets *net, int lost, int app_limited, uint64_t now)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t lost_bytes, delivered, t;

	if (b->lt_use_bw) {
		if ((b->mode == BBR_PROBE_BW) && b->round_start && (++b->lt_rtt_cnt >= BBR_LT_BW_MAX_RTTS)) {
			bbr_reset_lt_bw_sampling(b);
			bbr_reset_probe_bw(net, now);
		}
		return;
	}
	if (!b->lt_is_sampling) {
		if (!lost) {
			return;
		}
		bbr_reset_lt_bw_sampling_interval(b);
		b->lt_is_sampling = 1;
	}
	if (app_limited) {
		bbr_reset_lt_bw_sampling(b);
		return;
	}
	if (b->round_start && (b->lt_rtt_cnt < 0xff)) {
		b->lt_rtt_cnt++;
	}
	t = b->delivered_us - b->lt_last_stamp_us;
	if ((b->lt_rtt_cnt < BBR_LT_INTVL_MIN_RTTS) || (t < BBR_LT_INTVL_MIN_US)) {
		return;
	}
	if (t > BBR_LT_INTVL_MAX_US) {
		bbr_reset_lt_bw_sampling(b);
		return;
	}
	if (!lost) {
		return;
	}
	lost_bytes = b->lost - b->lt_last_lost;
	delivered = b->delivered - b->lt_last_delivered;
	if ((delivered == 0) || (lost_bytes * BBR_UNIT < BBR_LT_LOSS_THRESH * delivered)) {
		return;
	}
	bbr_lt_bw_interval_done(b, delivered * 1000000 / t);
}

/* A round trip ends when a chunk sent after the last round's end is acknowledged; and the delivery rate sample. */
static int
bbr_update_bw(struct sctp_nets *net, int lost, int after_timeout, uint64_t now)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t ack_elapsed, interval, bw;

	b->round_start = 0;
	if (!b->rs_have) {
		return (0);
	}
	if (b->rs_prior_delivered >= b->next_round_delivered) {
		b->next_round_delivered = b->delivered;
		b->round_count++;
		b->round_start = 1;
		b->packet_conservation = 0;
	}
	bbr_lt_bw_sampling(net, lost, b->rs_app_limited, now);
	/*
	 * The acknowledgement that ends a T3 episode takes in, against the retransmission's send time, all the receiver
	 * reported in it, which may be what reached it while its earlier answers were lost: a backlog over one round
	 * trip, not the path's rate.
	 */
	if (after_timeout) {
		return (0);
	}
	ack_elapsed = b->delivered_us - b->rs_prior_us;
	interval = b->rs_send_elapsed_us > ack_elapsed ? b->rs_send_elapsed_us : ack_elapsed;
	/* A sample over less than a round trip is acknowledgement compression, not the path's rate. */
	if ((interval == 0) || ((b->min_rtt_us != BBR_NO_RTT) && (interval < b->min_rtt_us))) {
		return (0);
	}
	bw = (b->delivered - b->rs_prior_delivered) * 1000000 / interval;
	/* An app-limited sample only counts when it shows more than the estimate. */
	if (!b->rs_app_limited || (bw >= bbr_max_bw(b))) {
		bbr_bw_update(b, b->round_count, bw);
	}
	return (1);
}

/* Linux's bbr_update_ack_aggregation: how much more than the estimate says acknowledgements bring at once. */
static void
bbr_update_ack_aggregation(struct sctp_nets *net, uint32_t acked)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t expected, extra;

	if (acked == 0) {
		return;
	}
	if (b->round_start) {
		if (b->extra_acked_win_rtts < 0x1f) {
			b->extra_acked_win_rtts++;
		}
		if (b->extra_acked_win_rtts >= BBR_EXTRA_ACKED_WIN_ROUNDS) {
			b->extra_acked_win_rtts = 0;
			b->extra_acked_win_idx = b->extra_acked_win_idx ? 0 : 1;
			b->extra_acked[b->extra_acked_win_idx] = 0;
		}
	}
	expected = bbr_bw(b) * (b->delivered_us - b->ack_epoch_us) / 1000000;
	/* A new epoch when acknowledgements come no faster than the estimate. */
	if (b->ack_epoch_acked <= expected) {
		b->ack_epoch_acked = 0;
		b->ack_epoch_us = b->delivered_us;
		expected = 0;
	}
	b->ack_epoch_acked += acked;
	extra = b->ack_epoch_acked - expected;
	if (extra > b->cwnd) {
		extra = b->cwnd;
	}
	if (extra > b->extra_acked[b->extra_acked_win_idx]) {
		b->extra_acked[b->extra_acked_win_idx] = (uint32_t)extra;
	}
}

/* The window's allowance for aggregated acknowledgements, once the pipe's measure is known. */
static uint64_t
bbr_ack_aggregation_cwnd(struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t aggr, max_aggr;

	if (!b->full_bw_reached) {
		return (0);
	}
	aggr = b->extra_acked[0] > b->extra_acked[1] ? b->extra_acked[0] : b->extra_acked[1];
	max_aggr = bbr_bw(b) * BBR_EXTRA_ACKED_MAX_US / 1000000;
	return (aggr < max_aggr ? aggr : max_aggr);
}

static int
bbr_is_next_cycle_phase(struct sctp_nets *net, uint64_t now, int lost)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	int full_length;
	uint64_t inflight = b->rs_prior_inflight;

	full_length = (b->min_rtt_us != BBR_NO_RTT) && (now - b->cycle_stamp_us > b->min_rtt_us);
	if (b->pacing_gain == BBR_UNIT) {
		return (full_length);
	}
	if (b->pacing_gain > BBR_UNIT) {
		/* Probing: until a round trip passed and the queue it built shows, or a loss says to stop. */
		return (full_length &&
		        (lost || (inflight >= bbr_inflight(net, bbr_max_bw(b), b->pacing_gain))));
	}
	/* Draining what probing queued: a round trip, or less once the queue is gone. */
	return (full_length || (inflight <= bbr_inflight(net, bbr_max_bw(b), BBR_UNIT)));
}

static void
bbr_check_full_bw_reached(struct sctp_bbr *b)
{
	uint64_t bw = bbr_max_bw(b);

	if (b->full_bw_reached || !b->round_start || b->rs_app_limited) {
		return;
	}
	if (bw >= b->full_bw * BBR_FULL_BW_THRESH / BBR_UNIT) {
		b->full_bw = bw;
		b->full_bw_cnt = 0;
		return;
	}
	if (++b->full_bw_cnt >= BBR_FULL_BW_CNT) {
		b->full_bw_reached = 1;
	}
}

static void
bbr_check_drain(struct sctp_nets *net, uint64_t now)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	if ((b->mode == BBR_STARTUP) && b->full_bw_reached) {
		b->mode = BBR_DRAIN;
	}
	if ((b->mode == BBR_DRAIN) && (net->flight_size <= bbr_inflight(net, bbr_max_bw(b), BBR_UNIT))) {
		bbr_reset_probe_bw(net, now);
	}
}

static void
bbr_update_min_rtt(struct sctp_nets *net, uint64_t now)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	int expired;

	expired = now > b->min_rtt_stamp_us + BBR_MIN_RTT_WIN_US;
	if ((b->rs_rtt_us != BBR_NO_RTT) && ((b->rs_rtt_us < b->min_rtt_us) || expired)) {
		b->min_rtt_us = b->rs_rtt_us;
		b->min_rtt_stamp_us = now;
	}
	if (expired && !b->idle_restart && (b->mode != BBR_PROBE_RTT)) {
		/* No lower round trip for 10 s: drain the queue for a moment to see the path's own. */
		b->mode = BBR_PROBE_RTT;
		bbr_save_cwnd(b);
		b->probe_rtt_done_us = 0;
	}
	if (b->mode == BBR_PROBE_RTT) {
		/* What it sends now says nothing of the bandwidth. */
		b->app_limited = (b->delivered + net->flight_size) ? (b->delivered + net->flight_size) : 1;
		if ((b->probe_rtt_done_us == 0) && (net->flight_size <= bbr_probe_rtt_cwnd(net))) {
			b->probe_rtt_done_us = now + BBR_PROBE_RTT_US;
			b->probe_rtt_round_done = 0;
			b->next_round_delivered = b->delivered;
		} else if (b->probe_rtt_done_us != 0) {
			if (b->round_start) {
				b->probe_rtt_round_done = 1;
			}
			if (b->probe_rtt_round_done && (now >= b->probe_rtt_done_us)) {
				b->min_rtt_stamp_us = now;
				if (b->prior_cwnd > b->cwnd) {
					b->cwnd = b->prior_cwnd;
				}
				bbr_reset_mode(net, now);
			}
		}
	}
	if (b->rs_have) {
		b->idle_restart = 0;
	}
}

static void
bbr_update_gains(struct sctp_bbr *b)
{
	switch (b->mode) {
	case BBR_STARTUP:
		b->pacing_gain = BBR_HIGH_GAIN;
		b->cwnd_gain = BBR_HIGH_GAIN;
		break;
	case BBR_DRAIN:
		b->pacing_gain = BBR_DRAIN_GAIN;
		b->cwnd_gain = BBR_HIGH_GAIN;
		break;
	case BBR_PROBE_BW:
		b->pacing_gain = b->lt_use_bw ? BBR_UNIT : bbr_pacing_gain[b->cycle_idx];
		b->cwnd_gain = BBR_CWND_GAIN;
		break;
	default:
		b->pacing_gain = BBR_UNIT;
		b->cwnd_gain = BBR_UNIT;
		break;
	}
}

static void
bbr_set_cwnd(struct sctp_tcb *stcb, struct sctp_nets *net, uint32_t acked, uint64_t bw, uint32_t gain)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t cwnd = b->cwnd, target;

	if (acked == 0) {
		goto done;
	}
	if (b->packet_conservation) {
		/* The first round of a recovery: send what was acknowledged, no more. */
		if (cwnd < (uint64_t)net->flight_size + acked) {
			cwnd = (uint64_t)net->flight_size + acked;
		}
		goto done;
	}
	target = bbr_inflight(net, bw, gain) + bbr_ack_aggregation_cwnd(net);
	if (b->full_bw_reached) {
		cwnd = cwnd + acked < target ? cwnd + acked : target;
	} else if ((cwnd < target) || (b->delivered < bbr_pkts(net, 10))) {
		cwnd += acked;
	}
	if (cwnd < bbr_pkts(net, BBR_MIN_CWND_PKTS)) {
		cwnd = bbr_pkts(net, BBR_MIN_CWND_PKTS);
	}
done:
	if ((b->mode == BBR_PROBE_RTT) && (cwnd > bbr_probe_rtt_cwnd(net))) {
		cwnd = bbr_probe_rtt_cwnd(net);
	}
	if ((stcb->asoc.max_cwnd > 0) && (cwnd > stcb->asoc.max_cwnd)) {
		cwnd = stcb->asoc.max_cwnd;
	}
	if (cwnd > 0x7fffffff) {
		cwnd = 0x7fffffff;
	}
	b->cwnd = (uint32_t)cwnd;
}

/* --- Pacing --- */

/* Sets net->cwnd, which every send path checks, to the model's window held to what pacing allows by now, and comes
 * back with the pacing timer when pacing, not the window, holds data back. */
static void
bbr_apply(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t now, elapsed, cap, room, need, ms;
	uint64_t rate = b->pacing_rate;

	if (rate == 0) {
		net->cwnd = b->cwnd;
		return;
	}
	now = bbr_now_us();
	elapsed = now > b->pace_stamp_us ? now - b->pace_stamp_us : 0;
	if (elapsed > 1000000) {
		elapsed = 1000000;
	}
	b->pace_stamp_us = now;
	b->pace_tokens += (int64_t)(rate * elapsed / 1000000);
	cap = rate * BBR_PACE_BURST_US / 1000000;
	if (cap < bbr_pkts(net, 2)) {
		cap = bbr_pkts(net, 2);
	}
	if (b->pace_tokens > (int64_t)cap) {
		b->pace_tokens = (int64_t)cap;
	}
	room = (uint64_t)net->flight_size + (b->pace_tokens > 0 ? (uint64_t)b->pace_tokens : 0);
	if (b->cwnd <= room) {
		net->cwnd = b->cwnd;
		return;
	}
	net->cwnd = (uint32_t)room;
	if (!bbr_has_unsent(stcb)) {
		/* Nothing waits: the next send or SACK comes back here. */
		return;
	}
	need = b->pace_tokens >= (int64_t)net->mtu ? 0 : (uint64_t)((int64_t)net->mtu - b->pace_tokens);
	ms = need * 1000 / rate + 1;
	b->pace_timer_ms = (uint32_t)(ms > 1000 ? 1000 : ms);
	sctp_timer_start(SCTP_TIMER_TYPE_PACING, stcb->sctp_ep, stcb, net);
}

/* --- One SACK's model update --- */

static void
bbr_check_recovery_end(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	struct sctp_tmit_chunk *first;

	if (b->ca_state == BBR_OPEN) {
		return;
	}
	first = TAILQ_FIRST(&stcb->asoc.sent_queue);
	if ((first == NULL) || SCTP_TSN_GT(first->rec.data.tsn, b->recovery_tsn)) {
		if (b->prior_cwnd > b->cwnd) {
			b->cwnd = b->prior_cwnd;
		}
		b->packet_conservation = 0;
		b->ca_state = BBR_OPEN;
	}
}

static void
bbr_on_ack(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t now = bbr_now_us(), bw;
	uint32_t acked = b->rs_acked;
	int lost = b->lost_pending;
	int after_timeout = 0;

	b->last_acked = acked;
	b->lost_pending = 0;
	if ((b->ca_state == BBR_LOSS) && (acked > 0)) {
		/* The path answers after a T3 timeout (see the note at the top). */
		if (b->prior_cwnd > b->cwnd) {
			b->cwnd = b->prior_cwnd;
		}
		b->ca_state = BBR_OPEN;
		after_timeout = 1;
		/*
		 * And the timer's backoff ends: the RTO is again what the round trip says. usrsctp restores it only when
		 * a chunk sent once is acknowledged (Karn), but after a T3 every chunk outstanding is a retransmission, so
		 * the doubled RTO, up to the 10 s maximum, would stay for every later loss of the tail.
		 */
		if (net->RTO_measured) {
			net->RTO = (net->lastsa >> SCTP_RTT_SHIFT) + net->lastsv;
			if (net->RTO < stcb->asoc.minrto) {
				net->RTO = stcb->asoc.minrto;
			}
			if (net->RTO > stcb->asoc.maxrto) {
				net->RTO = stcb->asoc.maxrto;
			}
		}
		net->error_count = 0;
	}
	if (!b->has_seen_rtt && (b->rs_rtt_us != BBR_NO_RTT)) {
		b->has_seen_rtt = 1;
		bbr_init_pacing_rate(net, b->rs_rtt_us);
	}
	if (bbr_update_bw(net, lost, after_timeout, now)) {
		bbr_update_ack_aggregation(net, acked);
	}
	if ((b->mode == BBR_PROBE_BW) && bbr_is_next_cycle_phase(net, now, lost)) {
		bbr_advance_cycle_phase(b, now);
	}
	bbr_check_full_bw_reached(b);
	bbr_check_drain(net, now);
	bbr_update_min_rtt(net, now);
	bbr_update_gains(b);
	bw = bbr_bw(b);
	bbr_set_pacing_rate(net, bw, b->pacing_gain);
	bbr_set_cwnd(stcb, net, acked, bw, b->cwnd_gain);
	b->rs_have = 0;
	b->rs_acked = 0;
	b->rs_rtt_us = BBR_NO_RTT;
}

/* --- The module's functions (sctp_cc_functions.c) --- */

void
sctp_bbr_set_initial_cc_param(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_association *asoc = &stcb->asoc;
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint32_t cwnd_in_mtu;
	uint64_t now = bbr_now_us();

	/* The initial window as sctp_set_initial_cc_param sets it (libdatachannel asks for 10 packets). */
	cwnd_in_mtu = SCTP_BASE_SYSCTL(sctp_initial_cwnd);
	if (cwnd_in_mtu == 0) {
		net->cwnd = min((net->mtu * 4), max((2 * net->mtu), SCTP_INITIAL_CWND));
	} else {
		if ((asoc->max_burst > 0) && (cwnd_in_mtu > asoc->max_burst)) {
			cwnd_in_mtu = asoc->max_burst;
		}
		net->cwnd = (net->mtu - sizeof(struct sctphdr)) * cwnd_in_mtu;
	}
	if ((asoc->max_cwnd > 0) && (net->cwnd > asoc->max_cwnd)) {
		net->cwnd = asoc->max_cwnd;
	}
	net->ssthresh = asoc->peers_rwnd;
	memset(b, 0, sizeof(*b));
	b->cwnd = net->cwnd;
	b->min_rtt_us = BBR_NO_RTT;
	b->min_rtt_stamp_us = now;
	b->rs_rtt_us = BBR_NO_RTT;
	b->delivered_us = now;
	b->first_sent_us = now;
	b->ack_epoch_us = now;
	b->ca_state = BBR_OPEN;
	bbr_reset_lt_bw_sampling(b);
	bbr_reset_startup(b);
	bbr_update_gains(b);
	bbr_init_pacing_rate(net, net->rtt);
	/* The initial window may go at once, as an unpaced sender's would. */
	b->pace_tokens = (int64_t)b->cwnd;
	b->pace_stamp_us = now;
	b->pace_timer_ms = 1;
}

void
sctp_bbr_cwnd_prepare_net_for_sack(struct sctp_tcb *stcb SCTP_UNUSED, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	b->rs_have = 0;
	b->rs_acked = 0;
	b->rs_lost = 0;
	b->rs_rtt_us = BBR_NO_RTT;
	b->rs_prior_inflight = net->flight_size;
	b->last_acked = 0;
}

void
sctp_bbr_cwnd_update_tsn_acknowledged(struct sctp_nets *net, struct sctp_tmit_chunk *tp1)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t now;

	/* sctp_strike_gap_ack_chunks calls this too, for a chunk it just marked for fast retransmit: a loss. */
	if (tp1->sent == SCTP_DATAGRAM_RESEND) {
		b->rs_lost += tp1->book_size;
		return;
	}
	now = bbr_now_us();
	b->delivered += tp1->book_size;
	b->delivered_us = now;
	b->rs_acked += tp1->book_size;
	if (b->app_limited && (b->delivered > b->app_limited)) {
		b->app_limited = 0;
	}
	if (tp1->rec.data.bbr_sent_us == 0) {
		/* Sent before this module was chosen: no stamps. */
		return;
	}
	/* The newest chunk this SACK acknowledges gives the rate sample. */
	if (!b->rs_have || (tp1->rec.data.bbr_delivered >= b->rs_prior_delivered)) {
		b->rs_have = 1;
		b->rs_prior_delivered = tp1->rec.data.bbr_delivered;
		b->rs_prior_us = tp1->rec.data.bbr_delivered_us;
		b->rs_app_limited = tp1->rec.data.bbr_app_limited;
		b->rs_send_elapsed_us = tp1->rec.data.bbr_sent_us > tp1->rec.data.bbr_first_sent_us ?
		    tp1->rec.data.bbr_sent_us - tp1->rec.data.bbr_first_sent_us : 0;
		b->first_sent_us = tp1->rec.data.bbr_sent_us;
	}
	/* Karn: no round trip from a retransmitted chunk. */
	if ((tp1->snd_count == 1) && (now > tp1->rec.data.bbr_sent_us) &&
	    (now - tp1->rec.data.bbr_sent_us < b->rs_rtt_us)) {
		b->rs_rtt_us = now - tp1->rec.data.bbr_sent_us;
	}
}

void
sctp_bbr_cwnd_update_after_sack(struct sctp_tcb *stcb, struct sctp_association *asoc,
                                int accum_moved SCTP_UNUSED, int reneged_all SCTP_UNUSED,
                                int will_exit SCTP_UNUSED)
{
	struct sctp_nets *net;

	TAILQ_FOREACH(net, &asoc->nets, sctp_next) {
		bbr_check_recovery_end(stcb, net);
		if ((net->cc_mod.bbr.rs_acked > 0) || net->cc_mod.bbr.rs_have) {
			bbr_on_ack(stcb, net);
		}
		bbr_apply(stcb, net);
	}
}

void
sctp_bbr_cwnd_update_after_fr(struct sctp_tcb *stcb, struct sctp_association *asoc)
{
	struct sctp_nets *net;
	struct sctp_bbr *b;
	struct sctp_tmit_chunk *lchk;
	uint64_t cwnd, lost;

	TAILQ_FOREACH(net, &asoc->nets, sctp_next) {
		/*
		 * SCTP's own fast recovery, as the RFC 2581 module enters it: the flags steer which TSNs later SACKs
		 * strike, so loss detection stays as it was. No cut of the window here.
		 */
		if (((asoc->fast_retran_loss_recovery == 0) || (asoc->sctp_cmt_on_off > 0)) && (net->net_ack > 0)) {
			lchk = TAILQ_FIRST(&asoc->send_queue);
			net->partial_bytes_acked = 0;
			asoc->fast_retran_loss_recovery = 1;
			asoc->fast_recovery_tsn = lchk == NULL ? asoc->sending_seq - 1 : lchk->rec.data.tsn - 1;
			net->fast_retran_loss_recovery = 1;
			net->fast_recovery_tsn = asoc->fast_recovery_tsn;
			sctp_timer_stop(SCTP_TIMER_TYPE_SEND, stcb->sctp_ep, stcb, net,
			                SCTP_FROM_SCTP_CC_FUNCTIONS + SCTP_LOC_1);
			sctp_timer_start(SCTP_TIMER_TYPE_SEND, stcb->sctp_ep, stcb, net);
		}
		/* BBR's response to what this SACK found lost. */
		b = &net->cc_mod.bbr;
		if (b->rs_lost == 0) {
			continue;
		}
		lost = b->rs_lost;
		b->rs_lost = 0;
		b->lost += lost;
		b->lost_pending = 1;
		if (b->ca_state == BBR_OPEN) {
			bbr_save_cwnd(b);
		}
		cwnd = b->cwnd > lost ? b->cwnd - lost : 0;
		if (b->ca_state == BBR_OPEN) {
			b->ca_state = BBR_RECOVERY;
			b->recovery_tsn = bbr_highest_sent_tsn(stcb);
			b->packet_conservation = 1;
			b->next_round_delivered = b->delivered;
			cwnd = (uint64_t)net->flight_size + b->last_acked;
		}
		if (b->packet_conservation && (cwnd < (uint64_t)net->flight_size + b->last_acked)) {
			cwnd = (uint64_t)net->flight_size + b->last_acked;
		}
		if (cwnd < bbr_pkts(net, BBR_MIN_CWND_PKTS)) {
			cwnd = bbr_pkts(net, BBR_MIN_CWND_PKTS);
		}
		b->cwnd = (uint32_t)(cwnd > 0x7fffffff ? 0x7fffffff : cwnd);
		bbr_apply(stcb, net);
	}
}

void
sctp_bbr_cwnd_update_after_timeout(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	struct sctp_tmit_chunk *chk;

	/* Everything outstanding is marked for retransmission: lost, as Linux counts an RTO. */
	TAILQ_FOREACH(chk, &stcb->asoc.sent_queue, sctp_next) {
		if ((chk->whoTo == net) && (chk->sent == SCTP_DATAGRAM_RESEND)) {
			b->lost += chk->book_size;
		}
	}
	bbr_save_cwnd(b);
	b->ca_state = BBR_LOSS;
	b->recovery_tsn = bbr_highest_sent_tsn(stcb);
	b->packet_conservation = 0;
	b->full_bw = 0;
	b->round_start = 1;
	/* A T3 ends a round and is a loss for the policer model, as Linux treats an RTO. */
	bbr_lt_bw_sampling(net, 1, 0, bbr_now_us());
	b->cwnd = bbr_pkts(net, BBR_MIN_CWND_PKTS);
	bbr_apply(stcb, net);
}

void
sctp_bbr_cwnd_update_exit_pf(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	/* Back from potentially failed: start small again, as the other modules do. */
	net->cc_mod.bbr.cwnd = bbr_pkts(net, BBR_MIN_CWND_PKTS);
	bbr_apply(stcb, net);
}

void
sctp_bbr_cwnd_update_after_ecn_echo(struct sctp_tcb *stcb SCTP_UNUSED, struct sctp_nets *net SCTP_UNUSED,
                                    int in_window SCTP_UNUSED, int num_pkt_lost SCTP_UNUSED)
{
}

void
sctp_bbr_cwnd_update_after_packet_dropped(struct sctp_tcb *stcb SCTP_UNUSED, struct sctp_nets *net SCTP_UNUSED,
                                          struct sctp_pktdrop_chunk *cp SCTP_UNUSED,
                                          uint32_t *bottle_bw SCTP_UNUSED, uint32_t *on_queue SCTP_UNUSED)
{
}

void
sctp_bbr_cwnd_update_after_output(struct sctp_tcb *stcb SCTP_UNUSED, struct sctp_nets *net SCTP_UNUSED,
                                  int burst_limit SCTP_UNUSED)
{
}

void
sctp_bbr_cwnd_chunk_sent(struct sctp_tcb *stcb SCTP_UNUSED, struct sctp_nets *net, struct sctp_tmit_chunk *chk)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;
	uint64_t now = bbr_now_us();

	if (net->flight_size == 0) {
		/* After an idle spell a rate sample starts from now, not from before it. */
		b->first_sent_us = now;
		b->delivered_us = now;
	}
	chk->rec.data.bbr_delivered = b->delivered;
	chk->rec.data.bbr_delivered_us = b->delivered_us;
	chk->rec.data.bbr_first_sent_us = b->first_sent_us;
	chk->rec.data.bbr_sent_us = now;
	chk->rec.data.bbr_app_limited = b->app_limited != 0;
	if (b->pacing_rate > 0) {
		b->pace_tokens -= chk->book_size;
	}
}

void
sctp_bbr_cwnd_update_packet_transmitted(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	/* Nothing more to send and room in the window: what is sent now cannot show the path's rate. */
	if (!bbr_has_unsent(stcb) && (net->flight_size < b->cwnd)) {
		b->app_limited = (b->delivered + net->flight_size) ? (b->delivered + net->flight_size) : 1;
	}
}

void
sctp_bbr_cwnd_new_transmission_begins(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	struct sctp_bbr *b = &net->cc_mod.bbr;

	/* Sending again after the application left the path idle: no PROBE_RTT for that, and in PROBE_BW at the
	 * estimate, not above it. */
	if (b->app_limited) {
		b->idle_restart = 1;
		if ((b->mode == BBR_PROBE_BW) && (bbr_bw(b) > 0)) {
			b->pacing_rate = bbr_rate(bbr_bw(b), BBR_UNIT);
		}
	}
	bbr_apply(stcb, net);
}

void
sctp_bbr_cwnd_pacing_timer(struct sctp_tcb *stcb, struct sctp_nets *net)
{
	bbr_apply(stcb, net);
}
