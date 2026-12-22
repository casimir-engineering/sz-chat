//! Encrypted controls on one acknowledged conference leg. Source generations
//! occupy the high 32 bits of downlink picture sequences, so an old UDP
//! picture can never be attributed to a different participant.
use super::*;
use std::collections::{HashMap, HashSet};

const CATALOG: u8 = 14;
const FOCUS: u8 = 15;
const SELECT: u8 = 16;
pub(super) const ALIAS: u8 = 17;
const LABEL: u8 = 18;
pub type Aliases = HashMap<Id, String>;

// Public, self-reported profile name only. Never fall back to a contact's
// local display name. Keep the numeric suffix outside the supplied text.
pub fn clean(raw: &str) -> String {
    let mut result = String::new();
    for c in raw.trim().chars() {
        if c.is_control()
            || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        {
            continue;
        }
        if result.len() + c.len_utf8() > 40 {
            break;
        }
        result.push(c);
    }
    result.trim().to_owned()
}
fn alias(data: &[u8]) -> Option<String> {
    let name = clean(std::str::from_utf8(data).ok()?);
    (!name.is_empty()).then_some(name)
}
const PAGE: usize = 45;
const MAX_PAGES: usize = 128;
pub type Id = [u8; 12];
pub const AUTO: Id = [0; 12];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: Id,
    pub kind: u8,
}
impl Source {
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let id = bytes.get(..12)?.try_into().ok()?;
        let kind = *bytes.get(12)?;
        (id != AUTO && (1..=2).contains(&kind)).then_some(Self { id, kind })
    }
    pub(super) fn write(self, out: &mut Vec<u8>) {
        out.extend(self.id);
        out.push(self.kind);
    }
    pub fn name(self, labels: &Aliases) -> String {
        let number = u32::from_be_bytes(self.id[8..].try_into().unwrap());
        match labels.get(&self.id) {
            Some(name) => format!("{name} · {number}"),
            None => format!("Participant {number}"),
        }
    }
    pub fn key(self) -> String {
        hex::encode(self.id)
    }
}

pub fn publish(out: &mut Value, sources: &[Source], current: Option<Source>, labels: &Aliases) {
    let visible = current.filter(|s| sources.contains(s));
    out["video_sources"] =
        Value::Array(sources.iter().map(|s| json!({"id":s.key(),"name":s.name(labels),"kind":kind(s.kind)})).collect());
    out["video_source"] = json!(visible.map(Source::key).unwrap_or_default());
    out["video_source_name"] = json!(visible.map(|s| s.name(labels)).unwrap_or_default());
}

pub fn requested(v: &Value, sources: &[Source], previous: Id) -> Id {
    match v["video_focus"].as_str() {
        Some("") => AUTO,
        Some(id) => sources.iter().find(|s| s.key() == id).map_or(AUTO, |s| s.id),
        None => previous,
    }
}

pub fn sole_screen(sources: &[Source]) -> Option<Source> {
    let mut screens = sources.iter().filter(|s| s.kind == 2);
    let first = screens.next()?;
    screens.next().is_none().then_some(*first)
}

pub fn extras(sources: &[Source], selected: Option<Source>, request: Id, mode: u8) -> Vec<Source> {
    if mode == 0 || request != AUTO || selected.is_none() || (mode != 2 && sole_screen(sources).is_some()) {
        return Vec::new();
    }
    sources.iter().copied().filter(|s| Some(*s) != selected).take(3).collect()
}

pub fn choose(sources: &[Source], request: Id, prior: Option<Source>, grid: bool) -> Option<Source> {
    if request == AUTO && !grid {
        if let Some(screen) = sole_screen(sources) {
            return Some(screen);
        }
    }
    sources
        .iter()
        .find(|s| s.id == request)
        .or_else(|| sources.iter().find(|s| Some(s.id) == prior.map(|x| x.id)))
        .or_else(|| sources.first())
        .copied()
}

#[derive(Default)]
struct PartialList {
    revision: u32,
    total: usize,
    next: usize,
    entries: Vec<Source>,
}

#[derive(Default)]
pub struct Endpoint {
    pub guest: bool,
    pub host: bool,
    pub number: Option<Id>,
    pub sent_alias: bool,
    alias: Option<String>,
    pub(super) aliases: Aliases,
    pending: Aliases,
    pub(super) focus: Id,
    pub(super) selected: Option<Source>,
    pub(super) generation: u32,
    pub(super) sources: Vec<Source>,
    revision: u32,
    partial: PartialList,
    sent: Option<Instant>,
}

impl Endpoint {
    fn catalog(&mut self, data: &[u8]) {
        if data.len() < 8 || data.len() > 8 + 13 * PAGE || (data.len() - 8) % 13 != 0 {
            return;
        }
        let revision = u32::from_be_bytes(data[..4].try_into().unwrap());
        let index = u16::from_be_bytes(data[4..6].try_into().unwrap()) as usize;
        let total = u16::from_be_bytes(data[6..8].try_into().unwrap()) as usize;
        if revision <= self.revision || total > MAX_PAGES || index >= total {
            return;
        }
        if index == 0 {
            self.partial = PartialList { revision, total, ..Default::default() };
        }
        let list = &mut self.partial;
        if revision != list.revision || index != list.next || list.total != total {
            return;
        }
        let Some(page) = data[8..].chunks_exact(13).map(Source::parse).collect::<Option<Vec<_>>>() else { return };
        list.entries.extend(page);
        list.next += 1;
        if list.next == total {
            let mut seen = HashSet::new();
            if !list.entries.iter().all(|s| seen.insert(s.id)) {
                return;
            }
            // Install names atomically with the list. Existing entries are
            // immutable for the lifetime of the stream, including refreshes.
            self.aliases.retain(|id, _| seen.contains(id));
            for (id, label) in self.pending.drain() {
                if seen.contains(&id) && !self.sources.iter().any(|s| s.id == id) {
                    self.aliases.insert(id, label);
                }
            }
            self.sources = std::mem::take(&mut list.entries);
            self.revision = revision;
            if !self.sources.iter().any(|s| s.id == self.focus) {
                self.focus = AUTO;
            }
        }
    }
    pub(super) fn current(&self) -> Option<Source> {
        self.selected.filter(|s| self.sources.contains(s) && (self.focus == AUTO || s.id == self.focus))
    }
    pub fn allow(&self, data: &[u8]) -> bool {
        !self.guest
            || (data.len() >= HEADER
                && self.current().is_some_and(|s| s.kind == data[14])
                && data[..4] == self.generation.to_be_bytes())
    }
    pub fn display(&self, out: &mut Value) {
        let current = self.current();
        if current.is_none_or(|s| out["video_kind"] != kind(s.kind)) {
            out["video_kind"] = json!("off");
            if let Some(map) = out.as_object_mut() {
                map.remove("video");
            }
        }
        publish(out, &self.sources, current, &self.aliases);
    }
    pub fn request(&mut self, v: &Value) -> Option<Vec<u8>> {
        let next = requested(v, &self.sources, self.focus);
        if next == self.focus && (next == AUTO || self.sent.is_some_and(|at| at.elapsed() < Duration::from_secs(2))) {
            return None;
        }
        self.focus = next;
        self.sent = Some(Instant::now());
        Some(next.to_vec())
    }
}

impl Video {
    pub(in crate::service::calls) fn stage_frame(&mut self, step: u8, data: &[u8]) {
        let ep = &mut self.endpoint;
        match step {
            // Guests can supply only their own name. The hub assigns IDs,
            // freezes the label on first publication and alone sends mappings.
            ALIAS if ep.host && ep.alias.is_none() && (1..=40).contains(&data.len()) => {
                ep.alias = alias(data);
            }
            LABEL if ep.guest && (13..=52).contains(&data.len()) && ep.pending.len() < PAGE * MAX_PAGES => {
                let id: Id = data[..12].try_into().unwrap();
                if let Some(label) = alias(&data[12..]) {
                    ep.pending.entry(id).or_insert(label);
                }
            }
            CATALOG if ep.guest => ep.catalog(data),
            SELECT if ep.guest && data.len() == 17 => {
                let generation = u32::from_be_bytes(data[..4].try_into().unwrap());
                if generation <= ep.generation {
                    return;
                }
                let selected = if data[4..] == [0; 13] {
                    None
                } else {
                    let Some(source) = Source::parse(&data[4..]) else { return };
                    Some(source)
                };
                ep.generation = generation;
                ep.selected = selected;
                self.rx = Rx {
                    expected: self.rx.expected,
                    floor: u64::from(generation) << 32,
                    need: selected.is_some(),
                    ..Default::default()
                };
            }
            FOCUS if ep.host && data.len() == 12 => {
                let id = data.try_into().unwrap();
                if id == AUTO || ep.sources.iter().any(|s| s.id == id) {
                    ep.focus = id;
                }
            }
            _ => {}
        }
    }
    pub(in crate::service::calls) fn hub(&mut self, number: impl FnOnce() -> Id) -> Id {
        if !self.endpoint.host {
            self.endpoint = Endpoint { host: true, number: Some(number()), ..Default::default() };
            self.rx = Rx::default();
            self.tx.begin_mixer();
            self.tx.source = 0;
            self.receive_codec = None;
        }
        self.endpoint.number.unwrap()
    }
    pub(in crate::service::calls) fn publisher_alias(&mut self) -> Option<&str> {
        let name = self.endpoint.alias.get_or_insert_with(String::new);
        (!name.is_empty()).then_some(name)
    }
    pub(in crate::service::calls) fn route(
        &mut self,
        mut sources: Vec<Source>,
        labels: &Aliases,
    ) -> (Option<Source>, Vec<(u8, Vec<u8>)>) {
        sources.truncate(PAGE * MAX_PAGES);
        let ep = &mut self.endpoint;
        if !sources.iter().any(|s| s.id == ep.focus) {
            ep.focus = AUTO;
        }
        let selected = choose(&sources, ep.focus, ep.selected, self.gallery.mode == 2);
        let changed = ep.selected != selected;
        let mut controls = Vec::new();
        let refresh = !sources.is_empty() && ep.sent.is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if ep.sources != sources || refresh {
            for source in &sources {
                if !ep.sources.iter().any(|s| s.id == source.id) {
                    if let Some(label) = labels.get(&source.id) {
                        let mut data = source.id.to_vec();
                        data.extend(label.as_bytes());
                        controls.push((LABEL, data));
                    }
                }
            }
            ep.sources = sources;
            ep.revision = ep.revision.saturating_add(1);
            ep.sent = Some(Instant::now());
            let pages = ep.sources.len().div_ceil(PAGE).max(1);
            for page in 0..pages {
                let mut packet = ep.revision.to_be_bytes().to_vec();
                packet.extend((page as u16).to_be_bytes());
                packet.extend((pages as u16).to_be_bytes());
                for source in ep.sources.iter().skip(page * PAGE).take(PAGE) {
                    source.write(&mut packet);
                }
                controls.push((CATALOG, packet));
            }
        }
        if changed {
            ep.selected = selected;
            ep.generation = ((self.tx.seq >> 32) as u32).saturating_add(1);
            self.tx.seq = u64::from(ep.generation) << 32;
            self.tx.reset();
            self.tx.format = None;
            self.tx.source = 0;
            self.tx.need = selected.is_some();
        }
        if changed || refresh {
            let mut data = ep.generation.to_be_bytes().to_vec();
            if let Some(source) = selected {
                source.write(&mut data);
            } else {
                data.extend([0; 13]);
            }
            controls.push((SELECT, data));
        }
        (selected, controls)
    }
}

pub(super) fn focus_step() -> u8 {
    FOCUS
}

#[cfg(test)]
mod tests {
    use super::super::tests::image;
    use super::*;

    fn source(n: u8) -> Source {
        let mut id = [0; 12];
        id[11] = n;
        Source { id, kind: 2 }
    }

    fn apply(guest: &mut Video, controls: &[(u8, Vec<u8>)]) {
        for (step, data) in controls {
            assert!(data.len() <= 600);
            guest.stage_frame(*step, data);
        }
    }

    #[test]
    fn delayed_same_kind_packets_and_replayed_controls_cannot_cross_switch_or_stop() {
        let (a, b) = (source(1), source(2));
        let mut hub = Video::default();
        hub.hub(|| source(3).id);
        let mut guest = Video::default();
        guest.endpoint.guest = true;
        let (_, first) = hub.route(vec![a, b], &Aliases::new());
        apply(&mut guest, &first);
        let delayed = image(hub.tx.seq + 1, 320).fragment(0, true);
        assert!(guest.endpoint.allow(&delayed));
        let focus = guest.endpoint.request(&json!({"video_focus":b.key()})).unwrap();
        assert!(!guest.endpoint.allow(&delayed));
        hub.stage_frame(FOCUS, &focus);
        let (_, second) = hub.route(vec![a, b], &Aliases::new());
        apply(&mut guest, &second);
        apply(&mut guest, &first);
        assert_eq!(guest.endpoint.current(), Some(b));
        let active = image(hub.tx.seq + 1, 320).fragment(0, true);
        assert!(guest.endpoint.allow(&active));
        assert!(!guest.endpoint.allow(&delayed));
        let (_, stop) = hub.route(vec![], &Aliases::new());
        apply(&mut guest, &stop);
        apply(&mut guest, &first);
        apply(&mut guest, &second);
        assert!(!guest.endpoint.allow(&active));
        assert_eq!(guest.endpoint.current(), None);
        assert!(guest.endpoint.sources.is_empty());
    }

    #[test]
    fn labels_are_bounded_role_scoped_and_immutable() {
        assert_eq!(clean("  \u{202e}Mei\u{000a}\u{200b} "), "Mei");
        assert_eq!(clean(&"汉".repeat(20)).len(), 39);
        assert_eq!(clean("  \t \n"), "");
        let (a, b) = (source(1), source(2));
        let mut hub = Video::default();
        hub.hub(|| a.id);
        hub.stage_frame(ALIAS, &[b'a'; 41]);
        hub.stage_frame(ALIAS, &[255]);
        hub.stage_frame(ALIAS, b"Mei");
        hub.stage_frame(ALIAS, b"Replacement");
        assert_eq!(hub.publisher_alias(), Some("Mei"));
        let labels = Aliases::from([(a.id, "Mei".to_string())]);
        let (_, controls) = hub.route(vec![a, b], &labels);
        // A guest cannot set the hub's catalog or impersonate another speaker.
        apply(&mut hub, &controls);
        assert!(hub.endpoint.aliases.is_empty());
        hub.stage_frame(FOCUS, &source(7).id);
        assert_eq!(hub.endpoint.focus, AUTO);
        let mut guest = Video::default();
        guest.endpoint.guest = true;
        apply(&mut guest, &controls);
        assert_eq!(a.name(&guest.endpoint.aliases), "Mei · 1");
        assert_eq!(b.name(&guest.endpoint.aliases), "Participant 2");
        let mut replacement = a.id.to_vec();
        replacement.extend(b"Replacement");
        guest.stage_frame(LABEL, &replacement);
        let (_, refresh) = hub.route(vec![a], &labels);
        apply(&mut guest, &refresh);
        assert_eq!(a.name(&guest.endpoint.aliases), "Mei · 1");
    }

    #[test]
    fn catalog_installs_only_complete_unique_pages() {
        let mut hub = Video::default();
        hub.hub(|| source(200).id);
        let mut guest = Video::default();
        guest.endpoint.guest = true;
        let items: Vec<_> = (1..=100).map(source).collect();
        let (_, catalog) = hub.route(items.clone(), &Aliases::new());
        apply(&mut guest, &catalog[1..]);
        assert!(guest.endpoint.sources.is_empty());
        apply(&mut guest, &catalog);
        assert_eq!(guest.endpoint.sources, items);
        let (_, duplicate) = hub.route(vec![source(1), source(1)], &Aliases::new());
        apply(&mut guest, &duplicate);
        assert_eq!(guest.endpoint.sources, items);
    }
}
