//! Which paths of a connection carry its data: all of them (ADR 0028 § 2). Every open path, its LAN, direct Internet
//! and relay ones alike, is selected, so noq sends on each up to its congestion window and the data is striped by what
//! each path delivers; when one dies, its share moves to the others within a round trip or two, on the same
//! connection and the same session (`vendor/iroh/src/szf.rs`, change 1). The first selected, the one iroh reports as
//! the connection's path, has the shortest round trip: a working direct path before the relay, and the relay before a
//! direct path not yet validated (whose round trip is still noq's first guess).

use iroh::endpoint::transports::{PathSelection, PathSelectionContext, PathSelector};

#[derive(Debug)]
pub(crate) struct EveryPath;

impl PathSelector for EveryPath {
    fn select(&self, ctx: &PathSelectionContext<'_>) -> PathSelection {
        let mut paths: Vec<_> = ctx
            .paths()
            .filter_map(|path| {
                let rtt = path.stats()?.rtt;
                Some((rtt, path))
            })
            .collect();
        paths.sort_by_key(|(rtt, _)| *rtt);
        let mut selection = PathSelection::none();
        for (_, path) in &paths {
            selection.add(path);
        }
        selection
    }
}
