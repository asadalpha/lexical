use rusqlite::{params, Connection};
#[derive(serde::Serialize)]
pub struct Entry {
    id: i64,
    created: i64,
    mode: String,
    text: String,
    duration: u32,
    application: Option<String>,
    model: Option<String>,
    processing: Option<String>,
    latency: Option<u32>,
}
fn open() -> Result<Connection, String> {
    let path = std::path::PathBuf::from(std::env::var_os("APPDATA").ok_or("No app data folder.")?)
        .join("WinFlow");
    std::fs::create_dir_all(&path).map_err(|_| "Cannot create history folder.")?;
    let mut db =
        Connection::open(path.join("history.sqlite3")).map_err(|_| "Cannot open history.")?;
    init(&mut db).map_err(|_| "Cannot initialize history.")?;
    Ok(db)
}
fn init(db: &mut Connection) -> rusqlite::Result<()> {
    db.execute_batch("PRAGMA secure_delete=ON;")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "
    CREATE TABLE IF NOT EXISTS transcripts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, created INTEGER NOT NULL DEFAULT (unixepoch()),
    mode TEXT NOT NULL, text TEXT NOT NULL, duration INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS history_preferences (
    id INTEGER PRIMARY KEY CHECK(id=1), retention_days INTEGER NOT NULL);",
    )?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 {
        tx.execute_batch(
            "ALTER TABLE transcripts ADD COLUMN application TEXT;
            ALTER TABLE transcripts ADD COLUMN model TEXT;
            ALTER TABLE transcripts ADD COLUMN processing TEXT;
            ALTER TABLE transcripts ADD COLUMN latency INTEGER;
            PRAGMA user_version=1;",
        )?;
    }
    tx.commit()
}
pub struct Details<'a> {
    pub application: Option<String>,
    pub model: &'a str,
    pub processing: &'a str,
    pub latency: u32,
}
pub fn save(mode: &str, text: &str, ms: u32, details: Details<'_>) -> Result<(), String> {
    let db = open()?;
    prune(&db).map_err(|_| "Cannot apply history retention.")?;
    db
        .execute(
            "INSERT INTO transcripts(mode,text,duration,application,model,processing,latency) VALUES(?,?,?,?,?,?,?)",
            params![mode, text, ms, details.application, details.model, details.processing, details.latency],
        )
        .map(|_| ())
        .map_err(|_| "Cannot save history.".into())
}
fn list(db: &Connection) -> rusqlite::Result<Vec<Entry>> {
    let mut stmt =
        db.prepare("SELECT id,created,mode,text,duration,application,model,processing,latency FROM transcripts ORDER BY id DESC")?;
    let rows = stmt.query_map([], |r| {
        Ok(Entry {
            id: r.get(0)?,
            created: r.get(1)?,
            mode: r.get(2)?,
            text: r.get(3)?,
            duration: r.get(4)?,
            application: r.get(5)?,
            model: r.get(6)?,
            processing: r.get(7)?,
            latency: r.get(8)?,
        })
    })?;
    rows.collect()
}
#[tauri::command]
pub fn history() -> Result<Vec<Entry>, String> {
    let db = open()?;
    prune(&db).map_err(|_| "Cannot apply history retention.")?;
    list(&db).map_err(|_| "Cannot read history.".into())
}
fn prune(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM transcripts WHERE created < unixepoch() - 86400 *
        (SELECT retention_days FROM history_preferences WHERE id=1 AND retention_days>0)",
        [],
    )?;
    Ok(())
}
#[tauri::command]
pub fn history_retention() -> Result<u32, String> {
    open()?
        .query_row(
            "SELECT COALESCE((SELECT retention_days FROM history_preferences WHERE id=1),0)",
            [],
            |r| r.get(0),
        )
        .map_err(|_| "Cannot read retention.".into())
}
#[tauri::command]
pub fn set_history_retention(days: u32) -> Result<(), String> {
    if !matches!(days, 0 | 7 | 30 | 90) {
        return Err("Select a supported retention period.".into());
    }
    let mut db = open()?;
    let tx = db.transaction().map_err(|_| "Cannot update retention.")?;
    tx.execute(
        "INSERT OR REPLACE INTO history_preferences VALUES(1,?)",
        [days],
    )
    .map_err(|_| "Cannot update retention.")?;
    prune(&tx).map_err(|_| "Cannot apply retention.")?;
    tx.commit().map_err(|_| "Cannot save retention.".into())
}
fn remove(db: &Connection, id: Option<i64>) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM transcripts WHERE ?1 IS NULL OR id=?1", [id])
}
#[tauri::command]
pub fn delete_history(id: i64) -> Result<(), String> {
    remove(&open()?, if id == 0 { None } else { Some(id) })
        .map(|_| ())
        .map_err(|_| "Cannot delete history.".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delete_one_then_all() {
        let mut db = Connection::open_in_memory().unwrap();
        init(&mut db).unwrap();
        db.execute_batch("INSERT INTO transcripts(mode,text,duration) VALUES('local','one',1),('cloud','two',2);").unwrap();
        let rows = list(&db).unwrap();
        assert_eq!(rows[0].text, "two");
        remove(&db, Some(rows[0].id)).unwrap();
        assert_eq!(list(&db).unwrap()[0].text, "one");
        remove(&db, None).unwrap();
        assert!(list(&db).unwrap().is_empty());
    }
    #[test]
    fn migrates_existing_entries_and_prunes_at_selected_age() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE transcripts (id INTEGER PRIMARY KEY, created INTEGER, mode TEXT, text TEXT, duration INTEGER);
            INSERT INTO transcripts VALUES(1, unixepoch()-8*86400,'Offline','old words',850);
            INSERT INTO transcripts VALUES(2, unixepoch(),'Offline','new words',900);").unwrap();
        init(&mut db).unwrap();
        init(&mut db).unwrap();
        prune(&db).unwrap();
        let entries = list(&db).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].text, "old words");
        assert!(entries[1].model.is_none());
        db.execute("INSERT INTO history_preferences VALUES(1,7)", [])
            .unwrap();
        prune(&db).unwrap();
        assert_eq!(list(&db).unwrap()[0].text, "new words");
        assert_eq!(list(&db).unwrap().len(), 1);
    }
}
