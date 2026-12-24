//! Which paths of a connection carry its data (ADR 0032): every direct one, and the relay only while there is none.
//! Every open direct path, its LAN and Internet ones alike, is selected, so noq sends on each up to its congestion
//! window and the data is striped by what each path delivers; when one dies, its share moves to the others within a
//! round trip or two, on the same connection and the same session (`vendor/iroh/src/szf.rs`, change 1). The relay stays
//! open beside them and carries nothing, until every direct path stops answering (change 9). The first selected, the
//! one iroh reports as the connection's path, has the shortest round trip.

use iroh::endpoint::transports::{PathSelection, PathSelectionContext, PathSelector};

#[derive(Debug)]
pub(crate) struct EveryPath;

impl PathSelector for EveryPath {
    fn select(&self, ctx: &PathSelectionContext<'_>) -> PathSelection {
        let mut paths: Vec<_> = ctx
            .paths()
            .filter_map(|path| {
                let rtt = path.stats()?.rtt;
                Some((path.network_path().is_relay(), rtt, path))
            })
            .collect();
        paths.sort_by_key(|(relay, rtt, _)| (*relay, *rtt));
        let direct = paths.iter().any(|(relay, ..)| !relay);
        let mut selection = PathSelection::none();
        for (_, _, path) in paths.iter().filter(|(relay, ..)| !(direct && *relay)) {
            selection.add(path);
        }
        selection
    }
}
