//! A CUDA session may re-arm only after clean shutdown. The SQLite claim is
//! committed *before* any native call, so a process death never becomes a loop.
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

const READY: &str = "ready";
const OFF: &str = "off";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Claim {
    Disabled,
    Armed,
    Recovered,
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS cuda_guard (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), state TEXT NOT NULL
         );",
    )?;
    Ok(db)
}

pub(super) fn set(path: &Path, state: &str) -> rusqlite::Result<()> {
    open(path)?.execute(
        "INSERT INTO cuda_guard(singleton,state) VALUES(1,?1)
         ON CONFLICT(singleton) DO UPDATE SET state=excluded.state",
        [state],
    )?;
    Ok(())
}

pub(super) fn disable(path: &Path) -> rusqlite::Result<()> {
    set(path, OFF)
}
pub(super) fn arm(path: &Path) -> rusqlite::Result<()> {
    set(path, READY)
}

pub(super) fn claim(path: &Path, token: &str) -> rusqlite::Result<Claim> {
    let mut db = open(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let state: Option<String> = tx
        .query_row(
            "SELECT state FROM cuda_guard WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let result = match state.as_deref() {
        Some(READY) => {
            tx.execute("UPDATE cuda_guard SET state=?1 WHERE singleton=1", [token])?;
            Claim::Armed
        }
        None | Some(OFF) => Claim::Disabled,
        Some(_) => {
            tx.execute("UPDATE cuda_guard SET state=?1 WHERE singleton=1", [OFF])?;
            Claim::Recovered
        }
    };
    tx.commit()?;
    Ok(result)
}

pub(super) fn clean_exit(path: &Path, token: &str) -> rusqlite::Result<()> {
    open(path)?.execute(
        "UPDATE cuda_guard SET state=?1 WHERE singleton=1 AND state=?2",
        params![READY, token],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_crash_recovery_cannot_be_undone_by_another_session() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("guard.db");
        assert_eq!(claim(&path, "first")?, Claim::Disabled);
        arm(&path)?;
        assert_eq!(claim(&path, "first")?, Claim::Armed);
        assert_eq!(claim(&path, "second")?, Claim::Recovered);
        clean_exit(&path, "first")?;
        assert_eq!(claim(&path, "third")?, Claim::Disabled);
        Ok(())
    }

    #[test]
    fn only_a_clean_enabled_session_rearms_next_launch() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("guard.db");
        arm(&path)?;
        assert_eq!(claim(&path, "first")?, Claim::Armed);
        clean_exit(&path, "other")?;
        clean_exit(&path, "first")?;
        assert_eq!(claim(&path, "second")?, Claim::Armed);
        disable(&path)?;
        clean_exit(&path, "second")?;
        assert_eq!(claim(&path, "third")?, Claim::Disabled);
        Ok(())
    }
}
