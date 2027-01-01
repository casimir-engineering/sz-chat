//! A reaction kept on this device when the chat cannot carry one. Never enters changes, sync or the outbox.
//! The message owns the row. Linked chats only offer choices supported by their connector.
use super::*;

const CREATE: &str = "CREATE TABLE IF NOT EXISTS device_reactions(
    seq INTEGER PRIMARY KEY REFERENCES messages(seq) ON DELETE CASCADE,
    chat TEXT NOT NULL, item TEXT NOT NULL, emoji TEXT NOT NULL, UNIQUE(chat,item));";

const CREATE_GROUP: &str = "CREATE TABLE IF NOT EXISTS device_group_reactions(
    seq INTEGER PRIMARY KEY REFERENCES group_history(seq) ON DELETE CASCADE,
    chat TEXT NOT NULL, item TEXT NOT NULL, emoji TEXT NOT NULL, UNIQUE(chat,item));
    CREATE TRIGGER IF NOT EXISTS device_group_clear AFTER UPDATE OF body ON group_history
    WHEN new.body IN('',char(0)) BEGIN DELETE FROM device_group_reactions WHERE seq=new.seq; END;";

fn eligible(id: &str) -> bool {
    !id.starts_with(REQUEST) && !id.starts_with("channel:") && !id.starts_with("group:")
        && !(id.starts_with(REF) && id.splitn(3, ':').nth(2) == Some(contacts::CONTACTS))
}

/// Add local reactions beside native counts. After the chat gains support the person may still remove a local one.
pub(in crate::service) fn shown(state: &State, id: &str, group: bool, data: &mut Value) {
    if group {
        if data["group_id"] != id || !matches!(data["state"].as_str(), Some("active" | "unavailable")) {
            return;
        }
    } else if !eligible(id) || data["conversation_id"] != id || !data["request"].is_null() {
        return;
    }
    if !data["features"].as_array().is_some_and(|all| all.iter().any(|f| f == "react")) {
        // A linked app without reaction support must not advertise a private substitute.
        // Keep earlier local choices stored in case the connector later gains support.
        if !group && id.starts_with(REF) {
            return;
        }
        if !data["features"].is_array() {
            data["features"] = json!([]);
        }
        if let Some(features) = data["features"].as_array_mut() {
            features.push(json!("react"));
        }
        data["reaction_choices"] = json!("any");
        data["reactions_local"] = json!(true);
    }
    let c = state.store.connection();
    let (table, rows, key) = if group {
        ("device_group_reactions", "messages", "history_id")
    } else {
        ("device_reactions", "items", "item_id")
    };
    if !szfriends_core::store::often::there(c, table) {
        return;
    }
    // One indexed check in chats without local marks. Otherwise look up only the current page.
    if !exists(c, &format!("SELECT 1 FROM {table} WHERE chat=?1 LIMIT 1"), [id]).unwrap_or(false) {
        return;
    }
    let sql = format!("SELECT emoji FROM {table} WHERE chat=?1 AND item=?2");
    let Ok(mut statement) = c.prepare_cached(&sql) else { return };
    let Some(items) = data[rows].as_array_mut() else { return };
    for item in items {
        if item["kind"] != "message" && item["kind"] != "transfer" {
            continue;
        }
        let Some(handle) = item[key].as_str() else { continue };
        let Ok(emoji) = statement.query_row([id, handle], |row| row.get::<_, String>(0)) else { continue };
        let chip = json!({"emoji":emoji,"count":1,"mine":true,"local":true});
        if let Some(all) = item["reactions"].as_array_mut() {
            all.push(chip);
        } else {
            item["reactions"] = json!([chip]);
        }
    }
}

pub(super) fn change(state: &mut State, id: &str, req: &Value) -> Answer {
    let emoji = req["emoji"].as_str().filter(|s| s.chars().count() <= 32 && !s.chars().any(char::is_control))
        .ok_or_else(|| IntentError::field("invalid_field", "emoji"))?;
    let c = state.store.connection();
    let item = req["item_id"].as_str().ok_or_else(unknown)?;
    let group = req["group_id"].as_str().or_else(|| id.strip_prefix("group:"));
    let id = group.unwrap_or(id);
    let (seq, native) = if group.is_some() {
        let seq = item.strip_prefix('h').and_then(|v| v.parse::<i64>().ok()).ok_or_else(unknown)?;
        if item != format!("h{seq}") || state.store.group_words(id, item).map_err(internal)?.is_none() {
            return Err(unknown());
        }
        let view = state.store.group_view(id, 1).map_err(internal)?;
        if !matches!(view["state"].as_str(), Some("active" | "unavailable")) {
            return Err(unavailable());
        }
        (seq, view["changes"] == true)
    } else if !eligible(id) {
        return Err(unavailable());
    } else if id.starts_with(REF) {
        sync(c)?;
        let (app, thread) = find(state, id)?;
        // Older snapshots may still offer a private reaction. Only permit clearing one.
        if !emoji.is_empty() {
            return Err(unavailable());
        }
        Reader::new(c)?.chat(state, &app, &thread)?.ok_or_else(unknown)?;
        let row = item_in(state, req, &app, &thread)?;
        if row.extra["recalled"] == true || row.extra["notice"] == true {
            return Err(IntentError::new("stale"));
        }
        (row.seq, true)
    } else {
        let person = state.store.person_with_conversation(id).map_err(internal)?.ok_or_else(unknown)?;
        let row = crate::service::facts::item_row(&state.store, id, item).ok_or_else(unknown)?;
        if state.item_facts(row).kind == ItemKind::Event {
            return Err(IntentError::new("stale"));
        }
        let sql = "SELECT seq FROM messages WHERE conversation_id=?1 AND item_id=?2";
        (c.often(sql, [id, item], |r| r.get(0)).map_err(internal)?, state.person_facts(&person).changes)
    };
    if native && !emoji.is_empty() {
        return Err(IntentError::new("stale"));
    }
    let (table, schema) = if group.is_some() {
        ("device_group_reactions", CREATE_GROUP)
    } else {
        ("device_reactions", CREATE)
    };
    c.execute_batch(schema).map_err(internal)?;
    if emoji.is_empty() {
        let sql = format!("DELETE FROM {table} WHERE seq=?1 AND chat=?2 AND item=?3");
        c.execute(&sql, params![seq, id, item]).map_err(internal)?;
    } else {
        let sql = format!("INSERT INTO {table}(seq,chat,item,emoji) VALUES(?1,?2,?3,?4)
            ON CONFLICT(seq) DO UPDATE SET emoji=excluded.emoji WHERE chat=excluded.chat AND item=excluded.item");
        if c.execute(&sql, params![seq, id, item, emoji]).map_err(internal)? == 0 {
            return Err(IntentError::new("stale"));
        }
    }
    state.changed();
    Ok(json!({"local":true}))
}
