/*-
 * SPDX-License-Identifier: BSD-3-Clause
 *
 * Shenzhen Friends: BBR congestion control for usrsctp (SCTP_CC_BBR). See sctp_cc_bbr.c.
 */

#ifndef _NETINET_SCTP_CC_BBR_H_
#define _NETINET_SCTP_CC_BBR_H_

struct sctp_tcb;
struct sctp_nets;
struct sctp_association;
struct sctp_tmit_chunk;
struct sctp_pktdrop_chunk;
struct sctp_cc_option;

void sctp_bbr_set_initial_cc_param(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_update_after_sack(struct sctp_tcb *stcb, struct sctp_association *asoc,
                                     int accum_moved, int reneged_all, int will_exit);
void sctp_bbr_cwnd_update_exit_pf(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_update_after_fr(struct sctp_tcb *stcb, struct sctp_association *asoc);
void sctp_bbr_cwnd_update_after_timeout(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_update_after_ecn_echo(struct sctp_tcb *stcb, struct sctp_nets *net,
                                         int in_window, int num_pkt_lost);
void sctp_bbr_cwnd_update_after_packet_dropped(struct sctp_tcb *stcb, struct sctp_nets *net,
                                               struct sctp_pktdrop_chunk *cp, uint32_t *bottle_bw,
                                               uint32_t *on_queue);
void sctp_bbr_cwnd_update_after_output(struct sctp_tcb *stcb, struct sctp_nets *net, int burst_limit);
void sctp_bbr_cwnd_update_packet_transmitted(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_update_tsn_acknowledged(struct sctp_nets *net, struct sctp_tmit_chunk *tp1);
void sctp_bbr_cwnd_new_transmission_begins(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_prepare_net_for_sack(struct sctp_tcb *stcb, struct sctp_nets *net);
void sctp_bbr_cwnd_chunk_sent(struct sctp_tcb *stcb, struct sctp_nets *net, struct sctp_tmit_chunk *chk);
void sctp_bbr_cwnd_pacing_timer(struct sctp_tcb *stcb, struct sctp_nets *net);

#endif
