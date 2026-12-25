//! The first invitations go to everybody chosen then. Posts pin the last joined member at commit time.
//! A durable cursor advances atomically with each batch, even across restarts.
use super::*;
const BATCH: usize = 128;

pub(super) fn install(c: &Connection) -> Result<()> {
    c.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS group_audience(
      gid TEXT REFERENCES group_threads(gid) ON DELETE CASCADE, pos INTEGER NOT NULL, root BLOB NOT NULL,
      PRIMARY KEY(gid,pos)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS group_dispatch(
      seq INTEGER PRIMARY KEY, wire TEXT NOT NULL UNIQUE, gid TEXT REFERENCES group_threads(gid) ON DELETE CASCADE,
      payload BLOB NOT NULL, created REAL NOT NULL, last_key BLOB NOT NULL, position INTEGER NOT NULL,
      through INTEGER NOT NULL, skip BLOB);
    ",
    )?;
    Ok(())
}

pub(super) fn joined(c: &Connection, gid: &str) -> Result<i64> {
    Ok(c.query_row("SELECT COALESCE(MAX(pos),0) FROM group_audience WHERE gid=?1", [gid], |r| r.get(0))?)
}
/// How many of those are in it now.
pub(super) fn people(c: &Connection, gid: &str) -> Result<i64> {
    let sql = "SELECT count(*) FROM group_audience WHERE gid=?1 AND length(root)=32";
    Ok(c.query_row(sql, [gid], |r| r.get(0))?)
}
pub(in crate::store::groups) fn append(c: &Connection, gid: &str, key: &Key) -> Result<()> {
    c.execute(
        "INSERT INTO group_audience SELECT ?1,?2,?3
         WHERE NOT EXISTS(SELECT 1 FROM group_audience WHERE gid=?1 AND root=?3)",
        params![gid, joined(c, gid)? + 1, key],
    )?;
    Ok(())
}
struct Job {
    gid: String,
    wire: String,
    payload: Vec<u8>,
    created: f64,
    last_key: Vec<u8>,
    position: i64,
    through: i64,
    skip: Option<Key>,
}
impl Job {
    fn step(mut self, c: &Connection) -> Result<Vec<String>> {
        let invite = self.through < 0;
        let mut q = c.prepare(if invite {
            "SELECT root,conv,0 FROM group_members WHERE gid=?1 AND root>?2 AND conv IS NOT NULL AND answer=0 ORDER BY root LIMIT ?3"
        } else {
            "SELECT a.root,m.conv,a.pos FROM group_audience a JOIN group_members m ON m.gid=a.gid AND m.root=a.root
            WHERE a.gid=?1 AND a.pos>?2 AND a.pos<=?4 AND (?5 IS NULL OR a.root<>?5) ORDER BY a.pos LIMIT ?3"
        })?;
        let mut cursor = if invite {
            q.query(params![self.gid, self.last_key, (BATCH + 1) as i64])?
        } else {
            q.query(params![self.gid, self.position, (BATCH + 1) as i64, self.through, self.skip])?
        };
        let mut insert = c.prepare(
            "INSERT INTO outbox(entry_id,conversation_id,kind,state,created_at,queued_at,updated_at,item_id,payload)
            SELECT ?1,?2,?3,0,?4,?4,?4,?5,?6 WHERE EXISTS(SELECT 1 FROM friends WHERE conversation_id=?2)",
        )?;
        let mut targets = Vec::new();
        let mut more = false;
        while let Some(row) = cursor.next()? {
            if targets.len() == BATCH {
                more = true;
                break;
            }
            self.last_key = row.get(0)?;
            self.position = row.get(2)?;
            let conv: String = row.get(1)?;
            insert.execute(params![
                new_identifier(),
                conv,
                OutboxKind::Group as i64,
                self.created,
                self.wire,
                self.payload
            ])?;
            targets.push(conv);
        }
        if more {
            c.execute("INSERT INTO group_dispatch(wire,gid,payload,created,last_key,position,through,skip)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(wire) DO UPDATE SET last_key=excluded.last_key,position=excluded.position",
                params![self.wire,self.gid,self.payload,self.created,self.last_key,self.position,self.through,self.skip])?;
        } else {
            c.execute("DELETE FROM group_dispatch WHERE wire=?1", [self.wire])?;
        }
        Ok(targets)
    }
}
pub(in crate::store::groups) fn enqueue(
    c: &Connection,
    gid: &str,
    wire: &str,
    event: &Value,
    skip: Option<&Key>,
    invite: bool,
) -> Result<Vec<String>> {
    let payload = serde_json::to_vec(event).map_err(|_| INVALID)?;
    if payload.len() > 25_600 {
        return Err(INVALID);
    }
    let through = if invite { -1 } else { joined(c, gid)? };
    Job {
        gid: gid.to_owned(),
        wire: wire.to_owned(),
        payload,
        created: unix_now(),
        last_key: Vec::new(),
        position: 0,
        through,
        skip: skip.copied(),
    }
    .step(c)
}

impl Store {
    pub fn pump_group_distribution(&mut self) -> Result<Vec<String>> {
        if !available(&self.conn)? {
            return Ok(vec![]);
        }
        self.write(|c|{
            let job=c.query_row("SELECT wire,gid,payload,created,last_key,position,through,skip FROM group_dispatch ORDER BY seq LIMIT 1",[],|r|
                Ok(Job{wire:r.get(0)?,gid:r.get(1)?,payload:r.get(2)?,created:r.get(3)?,last_key:r.get(4)?,position:r.get(5)?,through:r.get(6)?,skip:r.get(7)?})
            ).optional()?;
            if let Some(job)=job {job.step(c)}else{forget_kept(c)?;Ok(vec![])}
        })
    }
}
