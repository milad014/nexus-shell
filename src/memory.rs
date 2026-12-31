use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn database_path() -> PathBuf {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("nexus").join("memory.db")
}

fn open() -> Result<Connection, String> {
    let path = database_path();
    let parent = path.parent().ok_or("Invalid memory database path")?;
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create memory directory: {e}"))?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Cannot secure memory directory: {e}"))?;

    let connection =
        Connection::open(&path).map_err(|e| format!("Cannot open local memory: {e}"))?;
    connection
        .execute_batch(
            "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         PRAGMA busy_timeout=3000;
         CREATE TABLE IF NOT EXISTS settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS events (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             occurred_at INTEGER NOT NULL,
             command TEXT NOT NULL,
             cwd TEXT NOT NULL,
             exit_code INTEGER NOT NULL,
             category TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_events_time ON events(occurred_at DESC);
         CREATE INDEX IF NOT EXISTS idx_events_command ON events(command);
         CREATE TABLE IF NOT EXISTS memories (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             kind TEXT NOT NULL,
             title TEXT NOT NULL,
             content TEXT NOT NULL,
             confidence REAL NOT NULL DEFAULT 0.5,
             source_event_id INTEGER,
             created_at INTEGER NOT NULL,
             FOREIGN KEY(source_event_id) REFERENCES events(id)
         );
         CREATE TABLE IF NOT EXISTS memory_embeddings (
             memory_id INTEGER PRIMARY KEY,
             model TEXT NOT NULL,
             dimensions INTEGER NOT NULL,
             vector_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             FOREIGN KEY(memory_id) REFERENCES memories(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS feedback (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             event_id INTEGER,
             outcome TEXT NOT NULL,
             note TEXT NOT NULL DEFAULT '',
             created_at INTEGER NOT NULL,
             FOREIGN KEY(event_id) REFERENCES events(id)
         );
         CREATE TABLE IF NOT EXISTS suggestions (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             fingerprint TEXT NOT NULL UNIQUE,
             kind TEXT NOT NULL,
             title TEXT NOT NULL,
             content TEXT NOT NULL,
             evidence TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             status TEXT NOT NULL DEFAULT 'pending'
         );
         CREATE TABLE IF NOT EXISTS suggestion_feedback (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             suggestion_id INTEGER NOT NULL,
             outcome TEXT NOT NULL,
             note TEXT NOT NULL DEFAULT '',
             created_at INTEGER NOT NULL,
             FOREIGN KEY(suggestion_id) REFERENCES suggestions(id)
         );",
        )
        .map_err(|e| format!("Cannot initialize memory schema: {e}"))?;

    // Restrict the database file as well as its parent directory.
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    Ok(connection)
}

fn memory_enabled(db: &Connection) -> Result<bool, String> {
    let value: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key='enabled'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(value.as_deref() != Some("false"))
}

fn is_sensitive(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "pass=",
        "token=",
        "token ",
        "$token",
        "--token",
        "secret=",
        "client_secret",
        "refresh_token",
        "access_token",
        "api_key",
        "api-key",
        "$api_key",
        "authorization:",
        "bearer ",
        "cookie:",
        "set-cookie",
        "sshpass",
        "private_key",
        "private-key",
        "begin rsa private key",
        "begin openssh private key",
        "aws_secret_access_key",
        "--user",
        " -u ",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn record(command: &str, cwd: &str, exit_code: i32) -> Result<Value, String> {
    let command = command.trim();
    if command.is_empty() || command.len() > 4096 {
        return Ok(json!({"stored": false, "reason": "empty_or_oversized_command"}));
    }
    if is_sensitive(command) {
        return Ok(json!({"stored": false, "reason": "sensitive_command_filtered"}));
    }
    let db = open()?;
    if !memory_enabled(&db)? {
        return Ok(json!({"stored": false, "reason": "memory_paused"}));
    }

    let category = if exit_code == 0 {
        "command"
    } else {
        "failed_command"
    };
    db.execute(
        "INSERT INTO events (occurred_at, command, cwd, exit_code, category) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now(), command, cwd, exit_code, category]
    ).map_err(|e| format!("Cannot store event: {e}"))?;
    let event_id = db.last_insert_rowid();

    let repeated: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE command=?1 AND cwd=?2 AND exit_code=0",
            params![command, cwd],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;

    let first_word = command.split_whitespace().next().unwrap_or("");
    let low_value = matches!(
        first_word,
        "clear"
            | "ls"
            | "pwd"
            | "cd"
            | "exit"
            | "history"
            | "true"
            | "false"
            | "whoami"
            | "date"
            | "mx"
    );
    let suggestion = if exit_code == 0 && repeated >= 5 && !low_value {
        let fingerprint = format!("shortcut:{cwd}:{command}");
        let title = format!("Create a shortcut for {command}");
        let content = format!(
            "This command has succeeded {repeated} times in {cwd}. Consider creating a named alias or reusable project recipe. MILI has not changed your shell configuration."
        );
        let inserted = db.execute(
            "INSERT OR IGNORE INTO suggestions(fingerprint,kind,title,content,evidence,created_at)
             VALUES(?1,'shortcut_candidate',?2,?3,?4,?5)",
            params![
                fingerprint,
                title,
                content,
                json!({"command":command,"cwd":cwd,"successful_uses":repeated}).to_string(),
                now()
            ]
        ).map_err(|e| e.to_string())?;
        if inserted > 0 {
            Some(json!({"type":"shortcut_candidate","title":title,"content":content}))
        } else {
            None
        }
    } else {
        None
    };

    Ok(json!({
        "stored": true,
        "event_id": event_id,
        "category": category,
        "repeat_success_count": repeated,
        "suggestion": suggestion
    }))
}

pub fn stats() -> Result<Value, String> {
    let db = open()?;
    let enabled = memory_enabled(&db)?;
    let events: i64 = db
        .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let failures: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE exit_code != 0",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let memories: i64 = db
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let feedback: i64 = db
        .query_row(
            "SELECT (SELECT COUNT(*) FROM feedback) + (SELECT COUNT(*) FROM suggestion_feedback)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let pending_suggestions: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM suggestions WHERE status='pending'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "enabled": enabled,
        "pending_suggestions": pending_suggestions,
        "storage": "local",
        "database": database_path(),
        "events": events,
        "failed_commands": failures,
        "learned_memories": memories,
        "feedback_records": feedback
    }))
}

pub fn set_enabled(enabled: bool) -> Result<Value, String> {
    let db = open()?;
    db.execute(
        "INSERT INTO settings(key,value) VALUES('enabled',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![if enabled { "true" } else { "false" }],
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({"enabled": enabled, "storage": "local"}))
}

pub fn recall(query: &str) -> Result<Value, String> {
    let db = open()?;
    let needle = format!("%{}%", query.trim());
    let mut statement = db.prepare(
        "SELECT id, occurred_at, command, cwd, exit_code, category
         FROM events
         WHERE command LIKE ?1 COLLATE NOCASE OR cwd LIKE ?1 COLLATE NOCASE OR category LIKE ?1 COLLATE NOCASE
         ORDER BY occurred_at DESC LIMIT 20"
    ).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params![needle], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "timestamp": row.get::<_, i64>(1)?,
                "command": row.get::<_, String>(2)?,
                "cwd": row.get::<_, String>(3)?,
                "exit_code": row.get::<_, i32>(4)?,
                "category": row.get::<_, String>(5)?
            }))
        })
        .map_err(|e| e.to_string())?;
    let mut events = Vec::new();
    for row in rows {
        events.push(row.map_err(|e| e.to_string())?);
    }

    let mut statement = db.prepare(
        "SELECT id, kind, title, content, confidence, created_at
         FROM memories
         WHERE title LIKE ?1 COLLATE NOCASE OR content LIKE ?1 COLLATE NOCASE OR kind LIKE ?1 COLLATE NOCASE
         ORDER BY confidence DESC, created_at DESC LIMIT 20"
    ).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params![needle], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "kind": row.get::<_, String>(1)?,
                "title": row.get::<_, String>(2)?,
                "content": row.get::<_, String>(3)?,
                "confidence": row.get::<_, f64>(4)?,
                "timestamp": row.get::<_, i64>(5)?
            }))
        })
        .map_err(|e| e.to_string())?;
    let mut memories = Vec::new();
    for row in rows {
        memories.push(row.map_err(|e| e.to_string())?);
    }

    Ok(
        json!({"query": query, "events": events, "memories": memories, "count": events.len() + memories.len()}),
    )
}

pub fn insights() -> Result<Value, String> {
    let db = open()?;
    let mut frequent = db.prepare(
        "SELECT command, cwd, COUNT(*) AS uses, SUM(CASE WHEN exit_code = 0 THEN 1 ELSE 0 END) AS successes, SUM(CASE WHEN exit_code != 0 THEN 1 ELSE 0 END) AS failures
         FROM events GROUP BY command,cwd HAVING COUNT(*) >= 3
         ORDER BY uses DESC LIMIT 10"
    ).map_err(|e| e.to_string())?;
    let rows = frequent
        .query_map([], |row| {
            Ok(json!({
                "command": row.get::<_, String>(0)?,
                "cwd": row.get::<_, String>(1)?,
                "uses": row.get::<_, i64>(2)?,
                "successes": row.get::<_, i64>(3)?,
                "failures": row.get::<_, i64>(4)?
            }))
        })
        .map_err(|e| e.to_string())?;
    let mut patterns = Vec::new();
    for row in rows {
        patterns.push(row.map_err(|e| e.to_string())?);
    }

    for pattern in &patterns {
        let successes = pattern["successes"].as_i64().unwrap_or(0);
        if successes < 5 {
            continue;
        }
        let command = pattern["command"].as_str().unwrap_or("");
        let cwd = pattern["cwd"].as_str().unwrap_or("");
        let fingerprint = format!("shortcut:{cwd}:{command}");
        let title = format!("Create a shortcut for {command}");
        let content = format!(
            "This command has succeeded {successes} times in {cwd}. Consider creating a named alias or reusable project recipe. MILI has not changed your shell configuration."
        );
        db.execute(
            "INSERT OR IGNORE INTO suggestions(fingerprint,kind,title,content,evidence,created_at)
             VALUES(?1,'shortcut_candidate',?2,?3,?4,?5)",
            params![fingerprint, title, content, pattern.to_string(), now()],
        )
        .map_err(|e| e.to_string())?;
    }

    let recent_failures: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE exit_code != 0 AND occurred_at >= ?1",
            params![now() - 7 * 24 * 60 * 60],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;

    let mut statement = db
        .prepare(
            "SELECT id,kind,title,content,evidence,created_at
         FROM suggestions WHERE status='pending' ORDER BY created_at DESC LIMIT 20",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| {
            let evidence_text: String = row.get(4)?;
            let evidence = serde_json::from_str::<Value>(&evidence_text).unwrap_or(Value::Null);
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "type": row.get::<_, String>(1)?,
                "title": row.get::<_, String>(2)?,
                "content": row.get::<_, String>(3)?,
                "evidence": evidence,
                "created_at": row.get::<_, i64>(5)?,
                "status": "pending"
            }))
        })
        .map_err(|e| e.to_string())?;
    let mut suggestions = Vec::new();
    for row in rows {
        suggestions.push(row.map_err(|e| e.to_string())?);
    }

    Ok(json!({
        "window_days": 7,
        "recent_failures": recent_failures,
        "repeated_commands": patterns,
        "suggestions": suggestions
    }))
}

pub fn feedback_last(outcome: &str, note: &str) -> Result<Value, String> {
    let db = open()?;
    let suggestion: Option<(i64, String, String)> = db
        .query_row(
            "SELECT id,title,content FROM suggestions
         WHERE status='pending' ORDER BY created_at DESC,id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let Some((suggestion_id, title, content)) = suggestion else {
        return Err("No pending suggestion to rate. Run mx insights first.".into());
    };

    db.execute(
        "INSERT INTO suggestion_feedback(suggestion_id,outcome,note,created_at)
         VALUES(?1,?2,?3,?4)",
        params![suggestion_id, outcome, note, now()],
    )
    .map_err(|e| e.to_string())?;

    let status = if outcome == "correct" {
        "accepted"
    } else {
        "rejected"
    };
    db.execute(
        "UPDATE suggestions SET status=?1 WHERE id=?2",
        params![status, suggestion_id],
    )
    .map_err(|e| e.to_string())?;

    if outcome == "correct" {
        let learned_content = if note.trim().is_empty() {
            content
        } else {
            format!("{content}\nUser feedback: {note}")
        };
        db.execute(
            "INSERT INTO memories(kind,title,content,confidence,created_at)
             VALUES('validated_suggestion',?1,?2,0.9,?3)",
            params![title, learned_content, now()],
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(json!({
        "saved": true,
        "outcome": outcome,
        "suggestion_id": suggestion_id,
        "suggestion_status": status,
        "learned": outcome == "correct"
    }))
}

pub fn remember(kind: &str, title: &str, content: &str) -> Result<Value, String> {
    if title.trim().is_empty() || content.trim().is_empty() {
        return Err("Both --title and --content are required".into());
    }
    let db = open()?;
    db.execute(
        "INSERT INTO memories(kind,title,content,confidence,created_at) VALUES(?1,?2,?3,0.7,?4)",
        params![kind, title, content, now()],
    )
    .map_err(|e| e.to_string())?;
    let memory_id = db.last_insert_rowid();
    let model = env::var("MILI_EMBED_MODEL").unwrap_or_else(|_| "nomic-embed-text".into());
    let embedding_status = match crate::llm::embed_ollama(&model, &format!("{title}\n{content}")) {
        Ok(vector) => {
            db.execute("INSERT OR REPLACE INTO memory_embeddings(memory_id,model,dimensions,vector_json,created_at) VALUES(?1,?2,?3,?4,?5)",
                params![memory_id,model,vector.len() as i64,serde_json::to_string(&vector).unwrap_or_default(),now()])
                .map(|_| "embedded").unwrap_or("saved_without_embedding")
        }
        Err(_) => "saved_without_embedding",
    };
    Ok(
        json!({"saved": true, "id":memory_id, "kind": kind, "title": title, "embedding":embedding_status}),
    )
}

pub fn semantic_recall(query: &str) -> Result<Value, String> {
    if query.trim().is_empty() {
        return Err("A non-empty semantic query is required".into());
    }
    let model = env::var("MILI_EMBED_MODEL").unwrap_or_else(|_| "nomic-embed-text".into());
    let query_vector = crate::llm::embed_ollama(&model, query)?;
    let db = open()?;
    // Backfill older explicit memories that predate semantic indexing.
    let mut missing_stmt = db.prepare("SELECT id,title,content FROM memories WHERE id NOT IN (SELECT memory_id FROM memory_embeddings) ORDER BY id DESC LIMIT 200").map_err(|e|e.to_string())?;
    let missing_rows = missing_stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut missing = Vec::new();
    for row in missing_rows {
        missing.push(row.map_err(|e| e.to_string())?);
    }
    drop(missing_stmt);
    if !missing.is_empty() {
        let inputs = missing
            .iter()
            .map(|(_, title, content)| format!("{title}\n{content}"))
            .collect::<Vec<_>>();
        if let Ok(vectors) = crate::llm::embed_ollama_batch(&model, &inputs) {
            for ((memory_id, _, _), vector) in missing.iter().zip(vectors.iter()) {
                let _ = db.execute("INSERT OR REPLACE INTO memory_embeddings(memory_id,model,dimensions,vector_json,created_at) VALUES(?1,?2,?3,?4,?5)",
                    params![memory_id,model,vector.len() as i64,serde_json::to_string(vector).unwrap_or_default(),now()]);
            }
        }
    }
    let mut statement = db.prepare("SELECT m.id,m.kind,m.title,m.content,m.confidence,m.created_at,e.vector_json FROM memories m JOIN memory_embeddings e ON e.memory_id=m.id WHERE e.model=?1 ORDER BY m.created_at DESC LIMIT 1000").map_err(|e|e.to_string())?;
    let rows = statement
        .query_map(params![model], |row| {
            let vector_json: String = row.get(6)?;
            Ok((
                json!({
                    "id":row.get::<_,i64>(0)?,
                    "kind":row.get::<_,String>(1)?,
                    "title":row.get::<_,String>(2)?,
                    "content":row.get::<_,String>(3)?,
                    "confidence":row.get::<_,f64>(4)?,
                    "timestamp":row.get::<_,i64>(5)?
                }),
                vector_json,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut matches: Vec<(f32, Value)> = Vec::new();
    for row in rows {
        let (memory, vector_json) = row.map_err(|e| e.to_string())?;
        let vector: Vec<f32> = serde_json::from_str(&vector_json).map_err(|e| e.to_string())?;
        if vector.len() != query_vector.len() {
            continue;
        }
        let dot: f32 = vector.iter().zip(&query_vector).map(|(a, b)| a * b).sum();
        let norm_a = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        let norm_b = query_vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        let score = if norm_a > 0.0 && norm_b > 0.0 {
            dot / (norm_a * norm_b)
        } else {
            0.0
        };
        matches.push((score, memory));
    }
    matches.sort_by(|a, b| b.0.total_cmp(&a.0));
    let results: Vec<Value> = matches
        .into_iter()
        .take(10)
        .map(|(score, mut memory)| {
            memory["similarity"] = json!(score);
            memory
        })
        .collect();
    Ok(json!({"query":query,"model":model,"results":results,"count":results.len()}))
}

use rusqlite::OptionalExtension;

pub fn diagnose_last() -> Result<Value, String> {
    let db = open()?;
    let latest: Option<(i64, String, String, i32)> = db.query_row(
        "SELECT id, command, cwd, exit_code FROM events ORDER BY occurred_at DESC, id DESC LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    ).optional().map_err(|e| e.to_string())?;

    let Some((id, command, cwd, exit_code)) = latest else {
        return Ok(json!({"found": false, "message": "No command history has been recorded yet."}));
    };
    if exit_code == 0 {
        return Ok(json!({
            "found": true,
            "failed": false,
            "message": "The latest recorded command succeeded.",
            "command": command,
            "cwd": cwd
        }));
    }

    let previous_success: Option<(i64, String)> = db
        .query_row(
            "SELECT id, command FROM events
         WHERE command=?1 AND cwd=?2 AND exit_code=0 AND id<>?3
         ORDER BY occurred_at DESC LIMIT 1",
            params![command, cwd, id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let related_successes =
        if previous_success.is_none() {
            let executable = command.split_whitespace().next().unwrap_or("");
            let pattern = format!("{}%", executable);
            let mut statement = db
                .prepare(
                    "SELECT command, occurred_at FROM events
             WHERE command LIKE ?1 AND cwd=?2 AND exit_code=0 AND id<>?3
             ORDER BY occurred_at DESC LIMIT 5",
                )
                .map_err(|e| e.to_string())?;
            let rows = statement.query_map(params![pattern, cwd, id], |row| {
            Ok(json!({"command": row.get::<_, String>(0)?, "timestamp": row.get::<_, i64>(1)?}))
        }).map_err(|e| e.to_string())?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row.map_err(|e| e.to_string())?);
            }
            items
        } else {
            Vec::new()
        };

    Ok(json!({
        "found": true,
        "failed": true,
        "command": command,
        "cwd": cwd,
        "exit_code": exit_code,
        "previous_exact_success": previous_success.map(|(event_id, successful_command)| {
            json!({"event_id": event_id, "command": successful_command, "note": "This exact command succeeded previously in this directory; compare environment changes before retrying."})
        }),
        "related_successful_commands": related_successes,
        "safety": "MILI does not execute a suggested command automatically."
    }))
}

#[cfg(test)]
mod tests {
    use super::is_sensitive;

    #[test]
    fn filters_common_secret_patterns() {
        assert!(is_sensitive(
            "curl -H 'Authorization: Bearer abc' https://example.test"
        ));
        assert!(is_sensitive("export API_KEY=abc"));
        assert!(is_sensitive("sshpass -p hidden ssh host"));
        assert!(is_sensitive("curl -u user:password https://example.test"));
    }

    #[test]
    fn permits_ordinary_development_commands() {
        assert!(!is_sensitive("cargo test --workspace"));
        assert!(!is_sensitive("pnpm install"));
        assert!(!is_sensitive("git status --short"));
    }
}
