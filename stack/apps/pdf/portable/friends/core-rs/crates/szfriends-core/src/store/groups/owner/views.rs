use super::*;

pub(in crate::store::groups) fn summary(c: &Connection, gid: &str) -> Result<Value> {
    let t = Thread::load(c, gid)?;
    let state = t.state(c, gid)?;
    let (title, updated, count): (String, f64, i64) = c.query_row(
        "SELECT title,updated,invited FROM group_threads JOIN group_distribution USING(gid)
        WHERE gid=?1",
        [gid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let preview = c
        .query_row("SELECT body FROM group_history WHERE gid=?1 AND body!='' ORDER BY seq DESC LIMIT 1", [gid], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .unwrap_or_default()
        .chars()
        .take(140)
        .collect::<String>();
    let name = if t.owner() {
        "You".to_owned()
    } else {
        c.query_row("SELECT name FROM friends WHERE identity_pk=?1", [t.creator], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .unwrap_or_else(|| "Creator".into())
    };
    let mut data = json!({"group_id":gid,"title":title,"state":state,"can_send":state=="active",
        "member_count":count,"preview":preview,"updated_at":updated,"distribution":"owner","is_creator":t.owner(),"creator_name":name});
    if t.owner() {
        data["joined_count"] = json!(delivery::joined(c, gid)? + 1);
    }
    if state == "unavailable" && !t.eligible(c)? {
        data["unavailable_reason"] = json!(SINGLE_DEVICE);
    }
    Ok(data)
}
fn page(c: &Connection, gid: &str, offset: usize) -> Result<Value> {
    let t = Thread::load(c, gid)?;
    let mut q = c.prepare(
        "SELECT m.root,m.conv,m.answer,f.name FROM group_members m LEFT JOIN friends f
        ON m.conv=f.conversation_id AND m.root=f.identity_pk WHERE m.gid=?1 ORDER BY m.root LIMIT 501 OFFSET ?2",
    )?;
    let mut members = Vec::new();
    for row in q.query_map(params![gid, i64::try_from(offset).map_err(|_| INVALID)?], |r| {
        let key: Key = r.get(0)?;
        let conv: Option<String> = r.get(1)?;
        let answer: i64 = r.get(2)?;
        let name =
            if key == t.me { "You".into() } else { r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "Friend".into()) };
        Ok(json!({"name":name,"conversation_id":conv.as_deref().unwrap_or("you"),"self":key==t.me,
            "creator":key==t.creator,"joined":answer==1,"declined":answer<0}))
    })? {
        members.push(row?);
    }
    let more = members.len() > 500;
    members.truncate(500);
    Ok(json!({"members":members,"member_offset":offset,"has_more_members":more}))
}
impl Store {
    pub fn group_member_page(&self, gid: &str, offset: usize) -> Result<Value> {
        page(&self.conn, gid, offset)
    }
}
pub(in crate::store::groups) fn view(c: &Connection, gid: &str, limit: usize) -> Result<Value> {
    let mut data = summary(c, gid)?;
    let t = Thread::load(c, gid)?;
    let members = page(c, gid, 0)?;
    for k in ["members", "member_offset", "has_more_members"] {
        data[k] = members[k].clone();
    }
    let offset = limit.saturating_sub(300);
    let limit = limit.min(300);
    let mut q = c.prepare(
        "SELECT h.mid,h.sender,h.body,h.sent,p.wire,p.targets,p.alias,m.conv,f.name
        FROM group_history h JOIN group_posts p USING(gid,sender,mid)
        LEFT JOIN group_members m ON h.gid=m.gid AND h.sender=m.root
        LEFT JOIN friends f ON m.conv=f.conversation_id AND f.identity_pk=m.root
        WHERE h.gid=?1 AND h.body!='' ORDER BY h.seq DESC LIMIT ?2 OFFSET ?3",
    )?;
    let mut cursor = q.query(params![gid, limit as i64 + 1, offset as i64])?;
    let mut receipts = c.prepare(
        "SELECT count(*),coalesce(sum(state=?3),0),coalesce(sum(state=?4),0) FROM outbox WHERE item_id=?1 AND kind=?2",
    )?;
    let mut messages = vec![];
    while let Some(r) = cursor.next()? {
        let author: Key = r.get(1)?;
        let outgoing = author == t.me;
        let wire: String = r.get(4)?;
        let state = if outgoing {
            let (total, ok, fail): (i64, i64, i64) = receipts.query_row(
                params![wire, OutboxKind::Group as i64, OutboxState::Delivered as i64, OutboxState::Failed as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if total != r.get::<_, i64>(5)?
                && fail == 0
                && c.query_row("SELECT EXISTS(SELECT 1 FROM group_dispatch WHERE wire=?1)", [&wire], |r| {
                    r.get::<_, bool>(0)
                })?
            {
                "queued"
            } else if total != r.get::<_, i64>(5)? || fail != 0 {
                "failed"
            } else if ok != total {
                "queued"
            } else if t.owner() {
                "delivered"
            } else {
                "accepted_by_owner"
            }
        } else {
            "received"
        };
        let (name, conv) = if outgoing {
            ("You".to_owned(), "you".to_owned())
        } else if let Some(conv) = r.get::<_, Option<String>>(7)? {
            (r.get::<_, Option<String>>(8)?.unwrap_or_else(|| "Friend".into()), conv)
        } else {
            let mut h = Sha256::new();
            h.update(gid.as_bytes());
            h.update(author);
            let label = hex::encode(&h.finalize()[..4]);
            (format!("{} · {label}", r.get::<_, String>(6)?), format!("member-{label}"))
        };
        messages
            .push(json!({"message_id":wire,"sender":name,"sender_conversation_id":conv,"text":r.get::<_,String>(2)?,
            "sent_at":r.get::<_,f64>(3)?,"outgoing":outgoing,"state":state}));
    }
    data["has_earlier"] = json!(messages.len() > limit);
    data["has_later"] = json!(offset > 0);
    messages.truncate(limit);
    messages.reverse();
    data["messages"] = Value::Array(messages);
    Ok(data)
}
