//! Agent permissions are local to a profile. Prompt contents, API keys and
//! temporary grants never go into the database.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const AGENTS: &str = "szchat.agents.v1";

#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Grant {
    all: bool,
    chat_ids: BTreeSet<String>,
    folder_ids: BTreeSet<String>,
    titles: bool,
    excerpts: bool,
    share_folders: bool,
}
impl Grant {
    fn parse(value: &Value) -> Result<Self> {
        let g: Self = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if g.chat_ids.len() > 2000
            || g.folder_ids.len() > 512
            || g.chat_ids.iter().chain(&g.folder_ids).any(|s| s.is_empty() || s.len() > 256 || unsafe_text(s, false))
            || g.chat_ids.iter().any(|id| not_for_agents(id))
        {
            return Err(invalid());
        }
        Ok(g)
    }
    fn members<'a>(&'a self, book: &'a Book) -> HashSet<&'a str> {
        self.chat_ids
            .iter()
            .chain(book.folders.iter().filter(|f| self.folder_ids.contains(&f.id)).flat_map(|f| f.chat_ids.iter()))
            .map(String::as_str)
            .collect()
    }
}
#[derive(Serialize, Deserialize)]
struct Agent {
    id: String,
    name: String,
    model: String,
    version: u64,
    grant: Grant,
}
fn conflict() -> IntentError {
    IntentError::new("conflict")
}
fn lookup(agents: &[Agent], req: &Value) -> Result<usize> {
    agents
        .iter()
        .position(|a| req["agent_id"] == a.id && req["agent_version"].as_u64() == Some(a.version))
        .ok_or_else(conflict)
}
fn load(conn: &Connection) -> Result<Vec<Agent>> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM meta WHERE key=?1", [AGENTS], |r| r.get(0)).optional().map_err(internal)?;
    match raw {
        Some(s) => serde_json::from_str(&s).map_err(internal),
        None => Ok(vec![]),
    }
}

pub(super) fn manage(tx: rusqlite::Transaction<'_>, tickets: &mut Tickets, kind: &str, req: &Value) -> Answer {
    let mut agents = load(&tx)?;
    let mut saved = None;
    match kind {
        "assistant_agents" if !agents.is_empty() => return Ok(json!({"agents":agents})),
        "assistant_agents" => {}
        "assistant_agent_delete" => {
            let a = agents.remove(lookup(&agents, req)?);
            tickets.0.remove(&a.id);
        }
        "assistant_agent_save" => {
            let name = name(req["name"].as_str().ok_or_else(invalid)?)?;
            let model = req["model"].as_str().ok_or_else(invalid)?;
            let grant = Grant::parse(&req["grant"])?;
            let edit = if req.get("agent_id").is_some() || req.get("agent_version").is_some() {
                Some(lookup(&agents, req)?)
            } else {
                None
            };
            if name.chars().count() > 48
                || agents
                    .iter()
                    .enumerate()
                    .any(|(i, a)| Some(i) != edit && a.name.to_lowercase() == name.to_lowercase())
                || model.len() > 128
                || !model.contains('/')
                || model.split('/').any(str::is_empty)
                || !model.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.:".contains(&b))
            {
                return Err(invalid());
            }
            let (id, version) = match edit {
                Some(i) => (agents[i].id.clone(), agents[i].version + 1),
                None if agents.len() < 64 => (new_identifier(), 1),
                _ => return Err(invalid()),
            };
            tickets.0.remove(&id);
            let a = Agent { id, version, name, model: model.to_string(), grant };
            saved = Some(json!({"agent":a}));
            if let Some(i) = edit {
                agents[i] = a;
            } else {
                agents.push(a);
            }
        }
        _ => return Err(invalid()),
    }
    if agents.is_empty() {
        agents.push(Agent {
            id: new_identifier(),
            version: 1,
            name: "Assistant".into(),
            model: "openai/gpt-4.1-mini".into(),
            grant: Grant::default(),
        });
    }
    let data = serde_json::to_string(&agents).map_err(internal)?;
    if data.len() > 512 * 1024 {
        return Err(invalid());
    }
    tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [AGENTS, &data]).map_err(internal)?;
    tx.commit().map_err(internal)?;
    Ok(saved.unwrap_or_else(|| json!({"agents":agents})))
}

#[derive(Default)]
pub(crate) struct Tickets(HashMap<String, Ticket>);
struct Ticket {
    id: String,
    issued: Instant,
    revision: u64,
    stage: Stage,
}
enum Stage {
    Prompt([u8; 32]),
    Review([u8; 32], Vec<String>),
}
fn digest(v: &Value) -> [u8; 32] {
    Sha256::digest(v.to_string().as_bytes()).into()
}
fn fingerprint(req: &Value) -> [u8; 32] {
    digest(&json!([
        req["agent_id"],
        req["agent_version"],
        req["revision"],
        req["once"],
        req["prompt"],
        req["model"],
        req["history"],
        req["chats"],
        req["share_folders"],
        req["subfolders"],
        req["controls"]
    ]))
}
fn scope(agent: &Agent, book: &Book, req: &Value) -> Result<Vec<String>> {
    let permanent = &agent.grant;
    let once = Grant::parse(&req["once"])?;
    if req["model"] != agent.model || (req["share_folders"] == true && !(permanent.share_folders || once.share_folders))
    {
        return Err(invalid());
    }
    let fixed = permanent.members(book);
    let temporary = once.members(book);
    let mut ids = Vec::new();
    if let Some(chats) = req["chats"].as_array() {
        if chats.len() > 2000 {
            return Err(invalid());
        }
        for c in chats {
            let id = c["id"].as_str().ok_or_else(invalid)?;
            let p = permanent.all || fixed.contains(id);
            let t = once.all || temporary.contains(id);
            if !(p || t)
                || (c["title"] != "" && !(p && permanent.titles || t && once.titles))
                || (c.get("excerpt").is_some() && !(p && permanent.excerpts || t && once.excerpts))
            {
                return Err(invalid());
            }
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}
impl Tickets {
    fn take(&mut self, a: &Agent, req: &Value, revision: u64) -> Result<Ticket> {
        let t = self.0.get(&a.id).ok_or_else(conflict)?;
        if t.revision != revision || t.id != req["ticket"] || t.issued.elapsed() > Duration::from_secs(900) {
            return Err(conflict());
        }
        self.0.remove(&a.id).ok_or_else(conflict)
    }
    pub(super) fn prompt(&mut self, conn: &Connection, mut book: Book, kind: &str, req: &Value, current: &Value) -> Answer {
        // A linked app's conversations and channels do not exist for an agent, not even as
        // a gap in a folder. The proposal is applied to the full folders.
        for folder in &mut book.folders {
            folder.chat_ids.retain(|id| !not_for_agents(id));
        }
        let agents = load(conn)?;
        let a = &agents[lookup(&agents, req)?];
        let ids = scope(a, &book, req)?;
        let revision = book.revision;
        let hash = fingerprint(req);
        let mut ticket = if kind == "assistant_prepare" {
            self.0.remove(&a.id);
            Ticket { id: new_identifier(), issued: Instant::now(), revision, stage: Stage::Prompt(hash) }
        } else {
            let t = self.take(a, req, revision)?;
            if !matches!(t.stage,Stage::Prompt(d) if d==hash) {
                return Err(conflict());
            }
            t
        };
        let mut result = assistant::request(conn, book, kind, req, current)?;
        result["ticket"] = json!(ticket.id);
        if kind == "assistant_plan" {
            ticket.stage = Stage::Review(digest(&result["actions"]), ids);
        }
        self.0.insert(a.id.clone(), ticket);
        Ok(result)
    }
    pub(super) fn approve(&mut self, conn: &Connection, req: &Value, revision: u64) -> Result<()> {
        let agents = load(conn)?;
        let a = &agents[lookup(&agents, req)?];
        match self.take(a, req, revision)?.stage {
            Stage::Review(hash, ids) if hash == digest(&req["actions"]) => check_chats(conn, &ids, true),
            _ => Err(invalid()),
        }
    }
}
