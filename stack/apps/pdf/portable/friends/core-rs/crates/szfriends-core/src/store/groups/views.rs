//! Group subscription data. Local names only; group keys and wire envelopes never enter a view.
use super::*;

impl Group {
    fn summary(&self, c: &Connection) -> Result<Value> {
        let (preview, gone) = if self.agreed() { changes::preview(c, &self.id)? } else { Default::default() };
        let state = self.state();
        let mut summary = json!({"group_id":self.id,"latest_history_id":latest_history_id(c,&self.id)?,"unread_count":unread(c,&self.id)?,"title":self.title,"state":state,"member_count":self.members.len(),"is_creator":self.members.iter().any(|m|m.conv.is_none() && m.key==self.owner),
            "can_send":state=="active","preview":preview,"updated_at":self.updated});
        if let Some(sender) = gone.and_then(|key| self.members.iter().find(|m| m.key == key)) {
            summary["gone_by"] = json!(if sender.conv.is_some() { sender.name.as_str() } else { "" });
        }
        if !self.devices && state == "unavailable" {
            summary["unavailable_reason"] = json!(NEEDS_UPDATE);
        }
        Ok(summary)
    }

    fn messages(&self, c: &Connection, limit: usize, offset: usize) -> Result<Vec<Value>> {
        if !self.agreed() {
            return Ok(vec![]);
        }
        let mut rows=c.prepare(&format!("SELECT mid,sender,body,sent,seq,token FROM group_history h WHERE gid=?1 AND body!='' ORDER BY {NEWEST} LIMIT ?2 OFFSET ?3"))?;
        let mut receipts =
            c.prepare("SELECT count(*),sum(state=?3),sum(state=?4) FROM outbox WHERE item_id=?1 AND kind=?2")?;
        let mut messages = Vec::new();
        let mut cursor = rows.query(params![self.id, limit as i64, offset as i64])?;
        while let Some(row) = cursor.next()? {
            let mid: String = row.get(0)?;
            let key: Key = row.get(1)?;
            let sender = self.members.iter().find(|m| m.key == key).ok_or(INVALID)?;
            let outgoing = sender.conv.is_none();
            let state = if let Some(there) = own::elsewhere(row.get::<_, Option<String>>(5)?.as_deref()) {
                if there {
                    "delivered"
                } else {
                    "queued"
                }
            } else if outgoing {
                let (n, delivered, failed): (i64, Option<i64>, Option<i64>) = receipts.query_row(
                    params![mid, OutboxKind::Group as i64, OutboxState::Delivered as i64, OutboxState::Failed as i64],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                if n != self.members.len() as i64 - 1 || failed.unwrap_or(0) > 0 {
                    "failed"
                } else if delivered == Some(n) {
                    "delivered"
                } else {
                    "queued"
                }
            } else {
                "received"
            };
            let mut message = json!({"message_id":mid,"history_id":format!("h{}",row.get::<_,i64>(4)?),"sender":sender.name,"sender_conversation_id":sender.conv.as_deref().unwrap_or("you"),
                "text":row.get::<_,String>(2)?,"sent_at":row.get::<_,f64>(3)?,"outgoing":outgoing,"state":state});
            changes::describe(c, &self.id, &self.me().key, &key, &mid, &mut message)?;
            messages.push(message);
        }
        Ok(messages)
    }
}

/// How far the newest message got when it is the person's own: "waiting", "sent" (one of them has it, or the creator
/// who passes it on), "delivered" (all have it) or "failed".
fn newest_state(c: &Connection, gid: &str) -> Result<Option<&'static str>> {
    let sql = format!("SELECT sender,body FROM group_history h WHERE gid=?1 AND body!='' ORDER BY {NEWEST} LIMIT 1");
    let newest: Option<(Key, String)> = c.query_row(&sql, [gid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let me = own(c)?;
    if !newest.is_some_and(|(sender, body)| sender == me && body != changes::GONE) {
        return Ok(None);
    }
    let message = if owner::managed(c, gid)? {
        owner::view(c, gid, 1, 0)?["messages"][0].take()
    } else {
        Group::load(c, gid)?.messages(c, 1, 0)?.pop().unwrap_or_default()
    };
    Ok(match message["state"].as_str() {
        Some("delivered") => Some("delivered"),
        Some("accepted_by_owner") => Some("sent"),
        Some("failed") => Some("failed"),
        Some("queued") => {
            let sql = "SELECT EXISTS(SELECT 1 FROM outbox WHERE item_id=?1 AND kind=?2 AND state=?3)";
            let ids = params![message["message_id"].as_str(), OutboxKind::Group as i64, OutboxState::Delivered as i64];
            Some(if c.query_row(sql, ids, |r| r.get(0))? { "sent" } else { "waiting" })
        }
        _ => None,
    })
}

impl Store {
    pub fn groups_view(&self) -> Result<Value> {
        let mut groups = Vec::new();
        let c = &self.conn;
        if installed(c)? {
            let mut stmt = c.prepare("SELECT gid FROM group_threads ORDER BY updated DESC,gid")?;
            for gid in stmt.query_map([], |r| r.get::<_, String>(0))? {
                let gid = gid?;
                // One that cannot be shown does not take the others away.
                let summary = match owner::managed(c, &gid)? {
                    true => owner::summary(c, &gid),
                    false => Group::load(c, &gid).and_then(|group| group.summary(c)),
                };
                let Ok(mut summary) = summary else { continue };
                if let Some(state) = newest_state(c, &gid).ok().flatten() {
                    summary["newest_state"] = json!(state);
                }
                groups.push(summary);
            }
        }
        groups.iter_mut().try_for_each(|group| self.describe_group(group))?;
        Ok(json!({"groups":groups}))
    }

    pub fn group_view(&self, gid: &str, limit: usize) -> Result<Value> {
        self.group_window(gid, limit, None)
    }

    pub fn group_window(&self, gid: &str, limit: usize, anchor: Option<&str>) -> Result<Value> {
        let c = &self.conn;
        let mut offset = limit.saturating_sub(300);
        let size = limit.min(300);
        if let Some(handle) = anchor {
            let newer: Option<i64> = match self.group_row(gid, handle)? {
                Some(seq) => c.query_row(
                    "SELECT (SELECT count(*) FROM group_history n WHERE n.gid=?1 AND n.body!='' AND (n.pos,n.seq)>(h.pos,h.seq))
                    FROM group_history h WHERE gid=?1 AND body!='' AND seq=?2",
                    params![gid, seq], |row| row.get(0)).optional()?,
                // A line with no message before it.
                None => c.query_row("SELECT count(*) FROM group_history WHERE gid=?1 AND body!=''", [gid], |r| r.get(0)).optional()?,
            };
            offset += (newer.ok_or(StoreError::NotFound)? as usize).saturating_sub(25);
        }
        let mut data = self.group_slice(gid, size, offset)?;
        if let Some(handle) = anchor {
            if offset == 0 || limit <= 300 {
                if !data["messages"].as_array().is_some_and(|rows| rows.iter().any(|row| row["history_id"] == handle)) {
                    return Err(StoreError::NotFound);
                }
            }
            data["highlight_item_id"] = json!(handle);
        }
        Ok(data)
    }

    /// Where a message stands in its group's order, before its `seq`.
    pub fn group_message_position(&self, gid: &str, seq: i64) -> Result<f64> {
        let sql = "SELECT coalesce(pos, 0) FROM group_history WHERE gid=?1 AND seq=?2";
        Ok(self.conn.query_row(sql, params![gid, seq], |r| r.get(0)).optional()?.unwrap_or(0.0))
    }

    /// How many messages come before those older than this place, counted from the newest.
    pub fn group_messages_since(&self, gid: &str, place: (f64, i64)) -> Result<usize> {
        if !installed(&self.conn)? {
            return Ok(0);
        }
        let sql = "SELECT count(*) FROM group_history WHERE gid=?1 AND body!='' AND (pos,seq)>=(?2,?3)";
        let count: i64 = self.conn.query_row(sql, params![gid, place.0, place.1], |r| r.get(0))?;
        Ok(count as usize)
    }

    pub fn group_slice(&self, gid: &str, limit: usize, offset: usize) -> Result<Value> {
        let c = &self.conn;
        if owner::managed(c, gid)? {
            let mut data = owner::view(c, gid, limit, offset)?;
            self.describe_group(&mut data)?;
            return Ok(data);
        }
        let g = local_group(c, gid)?;
        let mut data = g.summary(c)?;
        let members: Vec<Value> = g
            .members
            .iter()
            .map(|m| {
                json!({"name":m.name,
            "conversation_id":m.conv.as_deref().unwrap_or("you"),"self":m.conv.is_none(),"creator":g.owner==m.key,
            "joined":m.answer==1,"declined":m.answer<0})
            })
            .collect();
        // A snapshot must stay within the IPC frame budget, even for all-escaped text.
        let mut messages = g.messages(c, limit + 1, offset)?;
        data["has_earlier"] = json!(messages.len() > limit);
        data["has_later"] = json!(offset > 0);
        data["changes"] = json!(data["state"] == "active" && changes::offered(c, gid)?);
        messages.truncate(limit);
        messages.reverse();
        data["messages"] = Value::Array(messages);
        data["members"] = Value::Array(members);
        self.describe_group(&mut data)?;
        Ok(data)
    }
}

// Live conference authority is independent of the paged member list. Only the
// original creator can host. Guests never need access to one another's keys.
impl Store {
    /// The row a `history_id` names, a line about who came or went too: then the message before it, if there is one.
    pub fn group_row(&self, gid: &str, handle: &str) -> Result<Option<i64>> {
        history_seq(handle).map_or_else(|| members::before_line(&self.conn, gid, handle), |seq| Ok(Some(seq)))
    }
    pub fn conference_members(&self, gid: &str) -> Result<Vec<String>> {
        let c = &self.conn;
        let me = own(c)?;
        if members::ended(c, gid)? {
            return Ok(vec![]);
        }
        let mut stmt = c.prepare(
            "SELECT m.conv FROM group_members m JOIN group_threads t USING(gid)
            WHERE m.gid=?1 AND t.owner=?2 AND m.answer=1 AND m.conv IS NOT NULL",
        )?;
        let list = stmt.query_map(params![gid, me], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(list)
    }
    pub fn conference_peer(&self, gid: &str, conv: &str, key: &Key, hosting: bool) -> Result<bool> {
        let c = &self.conn;
        // Recheck authorization on the authenticated device, including linked
        // device changes since the invitation. Never trust a display name.
        let me = own(c)?;
        let creator = if hosting { &me } else { key };
        Ok(friend(c, conv)? == *key
            && !members::ended(c, gid)?
            && own::single(c, &me)?
            && own::single(c, key)?
            && c.query_row(
                "SELECT EXISTS(SELECT 1 FROM group_threads t
             JOIN group_members a USING(gid) JOIN group_members b USING(gid)
             WHERE t.gid=?1 AND t.owner=?2 AND a.root=?3 AND a.answer=1 AND a.conv IS NULL
             AND b.root=?4 AND b.answer=1 AND b.conv=?5)",
                params![gid, creator, me, key, conv],
                |r| r.get(0),
            )?)
    }
}
