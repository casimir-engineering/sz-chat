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
    let (preview, gone) = changes::preview(c, gid)?;
    let name = if t.owner() {
        "You".to_owned()
    } else {
        let name = format!("SELECT {} FROM friends f WHERE f.identity_pk=?1", friend_name());
        c.query_row(&name, [t.creator], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .unwrap_or_else(|| "Creator".into())
    };
    let mut data = json!({"group_id":gid,"latest_history_id":latest_history_id(c,gid)?,"unread_count":super::super::unread(c,gid)?,"title":title,"state":state,"can_send":state=="active",
        "member_count":count,"preview":preview,"updated_at":updated,"distribution":"owner","is_creator":t.owner(),"creator_name":name});
    if let Some(sender) = gone {
        data["gone_by"] = json!(author_name(c, gid, &t.me, &sender)?);
    }
    if t.owner() {
        data["joined_count"] = json!(delivery::people(c, gid)? + 1);
    }
    if let Some(why) = t.over(c, gid)? {
        data["unavailable_reason"] = json!(why);
        data["notice"] = json!(members::notice(c, gid, &t.me, why, &name)?);
    } else if state == "unavailable" && !t.eligible(c, gid)? {
        data["unavailable_reason"] = json!(NEEDS_UPDATE);
    }
    Ok(data)
}
/// Who a line is from, as the view names them; empty for the person.
pub(in crate::store::groups) fn author_name(c: &Connection, gid: &str, me: &Key, sender: &Key) -> Result<String> {
    if sender == me {
        return Ok(String::new());
    }
    let name = format!(
        "SELECT {} FROM group_members m JOIN friends f ON m.conv=f.conversation_id AND f.identity_pk=m.root
        WHERE m.gid=?1 AND m.root=?2",
        friend_name()
    );
    let name: Option<Option<String>> = c.query_row(&name, params![gid, sender], |r| r.get(0)).optional()?;
    if let Some(name) = name {
        return Ok(name.unwrap_or_else(|| "Friend".into()));
    }
    let alias = "SELECT alias FROM group_posts WHERE gid=?1 AND sender=?2 LIMIT 1";
    let alias: Option<String> = c.query_row(alias, params![gid, sender], |r| r.get(0)).optional()?;
    Ok(super::super::guest_name(gid, sender, alias.as_deref().unwrap_or("Member")).0)
}
fn page(c: &Connection, gid: &str, offset: usize) -> Result<Value> {
    let t = Thread::load(c, gid)?;
    let mut q = c.prepare(&format!(
        "SELECT m.root,m.conv,m.answer,{} FROM group_members m LEFT JOIN friends f
        ON m.conv=f.conversation_id AND m.root=f.identity_pk WHERE m.gid=?1 ORDER BY m.root LIMIT 501 OFFSET ?2",
        friend_name()
    ))?;
    let mut members = Vec::new();
    for row in q.query_map(params![gid, i64::try_from(offset).map_err(|_| INVALID)?], |r| {
        let key: Key = r.get(0)?;
        let conv: Option<String> = r.get(1)?;
        let answer: i64 = r.get(2)?;
        let name =
            if key == t.me { "You".into() } else { r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "Friend".into()) };
        let member = json!({"name":name,"conversation_id":conv.as_deref().unwrap_or("you"),"self":key==t.me,
            "creator":key==t.creator,"joined":answer==1,"declined":answer<0});
        Ok((key, answer, member))
    })? {
        let (key, answer, mut member) = row?;
        // Their invitation waits for that, not for their answer.
        if t.owner() && answer == 0 && own::must_update(c, &t.me, &key)? {
            member["needs_update"] = json!(true);
        }
        members::describe(c, gid, &key, &mut member)?;
        members.push(member);
    }
    if !t.owner() && members.len() <= 500 {
        let before: i64 = c.query_row("SELECT count(*) FROM group_members WHERE gid=?1", [gid], |r| r.get(0))?;
        let from = offset.saturating_sub(before as usize);
        let room = 501 - members.len();
        members.extend(mentions::guest_rows(c, gid)?.into_iter().skip(from).take(room));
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
pub(in crate::store::groups) fn view(c: &Connection, gid: &str, limit: usize, offset: usize) -> Result<Value> {
    let mut data = summary(c, gid)?;
    let t = Thread::load(c, gid)?;
    let members = page(c, gid, 0)?;
    for k in ["members", "member_offset", "has_more_members"] {
        data[k] = members[k].clone();
    }
    let mut q = c.prepare(&format!(
        "SELECT h.mid,h.sender,h.body,h.sent,p.wire,p.targets,p.alias,m.conv,{},h.seq,h.token,coalesce(h.pos,0)
        FROM group_history h JOIN group_posts p USING(gid,sender,mid)
        LEFT JOIN group_members m ON h.gid=m.gid AND h.sender=m.root
        LEFT JOIN friends f ON m.conv=f.conversation_id AND f.identity_pk=m.root
        WHERE h.gid=?1 AND h.body!='' ORDER BY {NEWEST} LIMIT ?2 OFFSET ?3",
        friend_name()
    ))?;
    let mut cursor = q.query(params![gid, limit as i64 + 1, offset as i64])?;
    let mut receipts = c.prepare(
        "SELECT count(*),coalesce(sum(state=?3),0),coalesce(sum(state=?4),0) FROM outbox WHERE item_id=?1 AND kind=?2",
    )?;
    let mut messages = vec![];
    let mut places = vec![];
    while let Some(r) = cursor.next()? {
        let author: Key = r.get(1)?;
        let outgoing = author == t.me;
        let wire: String = r.get(4)?;
        let there = own::elsewhere(r.get::<_, Option<String>>(10)?.as_deref());
        let state = if let Some(there) = there {
            match (there, t.owner()) {
                (false, _) => "queued",
                (true, true) => "delivered",
                (true, false) => "accepted_by_owner",
            }
        } else if outgoing {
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
            super::super::guest_name(gid, &author, &r.get::<_, String>(6)?)
        };
        let mut message = json!({"message_id":wire,"history_id":format!("h{}",r.get::<_,i64>(9)?),"sender":name,"sender_conversation_id":conv,"text":r.get::<_,String>(2)?,
            "sent_at":r.get::<_,f64>(3)?,"outgoing":outgoing,"state":state});
        changes::describe(c, gid, &t.me, &author, &r.get::<_, String>(0)?, &mut message)?;
        messages.push(message);
        places.push(r.get::<_, f64>(11)?);
    }
    data["changes"] = json!(data["state"] == "active" && changes::offered(c, gid)?);
    data["has_earlier"] = json!(messages.len() > limit);
    data["has_later"] = json!(offset > 0);
    messages.truncate(limit);
    places.truncate(limit);
    messages.reverse();
    places.reverse();
    // Between the messages shown; before the first and after the last only where nothing else is.
    let (from, to) = (places.first().copied(), places.last().copied());
    for (at, line) in members::lines(c, gid)? {
        let early = data["has_earlier"] == true && from.is_none_or(|from| at < from);
        let late = offset > 0 && to.is_none_or(|to| at > to);
        if limit > 0 && !early && !late {
            let place = places.partition_point(|there| *there <= at);
            places.insert(place, at);
            messages.insert(place, line);
        }
    }
    data["messages"] = Value::Array(messages);
    Ok(data)
}
