//! What the host connection reported, routed: the driver's sids, the download links', Add by ID's and joining's
//! (`online.rs`'s thread runs it).

use super::{Host, IdExchanges, JoinPipes, OnlineEvent, World};
use crate::driver::DriverEvent;
use crate::host::{HostOutcome, Via};

impl World {
    pub(super) fn outcome(&mut self, outcome: HostOutcome) {
        match outcome {
            HostOutcome::Mailbox(data) => {
                let _ = self.events.send(OnlineEvent::Mailbox(data));
            }
            HostOutcome::UpdateRequired(required) => {
                let _ = self.events.send(OnlineEvent::UpdateRequired(required));
            }
            HostOutcome::Available(available) => {
                if available {
                    self.driver.host_available();
                    self.resolve_stun();
                    self.links.register_all(&mut self.host);
                }
                let _ = self.events.send(OnlineEvent::Available(available));
            }
            HostOutcome::Reserved(id, attestation) => {
                let _ = self.events.send(OnlineEvent::Reserved(id, attestation));
            }
            HostOutcome::ReservationWaits => {
                let _ = self.events.send(OnlineEvent::ReservationWaits);
            }
            HostOutcome::PreJoinReleased(released) => {
                let _ = self.events.send(OnlineEvent::PreJoinReleased(released));
            }
            HostOutcome::ListChanged(list) => {
                let _ = self.events.send(OnlineEvent::HostList(list));
            }
            HostOutcome::PublishDue => self.publish(),
            HostOutcome::Removed => {
                let _ = self.events.send(OnlineEvent::Removed);
            }
            HostOutcome::Incoming { sid, via: Via::Rendezvous, payload, .. } => {
                self.driver.incoming(sid, &payload, &mut Host { client: &mut self.host });
            }
            HostOutcome::Incoming { sid, via: Via::Link, link_id: Some(link_id), payload } => {
                let stun = self.driver.context.stun_uri();
                self.links.incoming(&mut self.host, sid, link_id, &payload, stun);
            }
            HostOutcome::Incoming { sid, via: Via::FriendsId, payload, .. } => {
                let (identity, now) = (self.driver.context.identity.clone(), self.now());
                self.by_id.incoming(&mut self.host, &identity, sid, &payload, now);
            }
            HostOutcome::Incoming { sid, via: Via::Join, payload, .. } => {
                let (identity, now) = (self.driver.context.identity.clone(), self.now());
                self.join.incoming(&mut self.host, &identity, sid, &payload, now);
            }
            HostOutcome::Incoming { sid, .. } => self.host.close_sid(&sid),
            HostOutcome::Opened { token, sid, .. } if IdExchanges::owns_token(token) => {
                self.by_id.opened(&mut self.host, token, sid);
            }
            HostOutcome::Opened { token, sid, .. } if JoinPipes::owns_token(token) => {
                self.join.opened(&mut self.host, token, sid);
            }
            HostOutcome::Opened { token, sid, .. } => {
                self.driver.sid_opened(token, sid, &mut Host { client: &mut self.host });
            }
            HostOutcome::Payload { sid, payload } if self.by_id.owns_sid(&sid) => {
                let now = self.now();
                self.by_id.payload(&mut self.host, &sid, &payload, now);
            }
            HostOutcome::Payload { sid, payload } if self.join.owns_sid(&sid) => {
                let now = self.now();
                self.join.payload(&mut self.host, &sid, &payload, now);
            }
            HostOutcome::Payload { sid, payload } => {
                self.driver.sid_payload(&sid, &payload, &mut Host { client: &mut self.host });
                self.links.payload(&mut self.host, &sid, &payload);
            }
            HostOutcome::SidEnded { sid } if self.by_id.owns_sid(&sid) => self.by_id.sid_ended(&mut self.host, &sid),
            HostOutcome::SidEnded { sid } if self.join.owns_sid(&sid) => self.join.sid_ended(&mut self.host, &sid),
            HostOutcome::SidEnded { sid } => {
                self.driver.sid_ended(&sid, &mut Host { client: &mut self.host });
                self.links.sid_ended(&sid);
            }
            HostOutcome::Relay { token, credentials } => {
                if !self.links.relay_credentials(&mut self.host, token, credentials.clone()) {
                    self.driver.relay_credentials(token, credentials, &mut Host { client: &mut self.host });
                }
            }
            HostOutcome::Records { token, blobs } => self.records(token, blobs),
            HostOutcome::LinkRegistered { link_id, ok } => self.links.registered(link_id, ok),
        }
    }

    /// The route planner wants a direct try toward this friend now (ADR 0027 rule 3), once checked in.
    pub(super) fn try_direct(&mut self, friend: [u8; 32]) {
        if self.host.is_checked_in() && self.host.host_id().is_some() {
            self.driver.try_direct_now(&friend, &mut Host { client: &mut self.host });
        }
    }

    pub(super) fn open_relay(&mut self, friend: [u8; 32]) {
        if self.host.is_checked_in() && self.host.host_id().is_some() {
            self.driver.open_relay_now(&friend, &mut Host { client: &mut self.host });
        }
    }

    pub(super) fn forward_driver_events(&mut self) {
        for event in self.driver.take_events() {
            let event = match event {
                DriverEvent::Stream { friend, stream, route, initiator } => {
                    OnlineEvent::Stream { friend, stream, route, initiator }
                }
                DriverEvent::QuicStream { friend, stream, route, initiator } => {
                    OnlineEvent::QuicStream { friend, stream, route, initiator }
                }
                DriverEvent::ReachChanged(friend) => OnlineEvent::ReachChanged(friend),
                DriverEvent::DirectTry { friend, trying, direct } => OnlineEvent::DirectTry { friend, trying, direct },
                DriverEvent::KeyChanged { friend, static_key } => OnlineEvent::KeyChanged { friend, static_key },
                DriverEvent::AttemptEnded { friend, entry, .. } => OnlineEvent::AttemptEnded { friend, entry },
            };
            let _ = self.events.send(event);
        }
    }
}
