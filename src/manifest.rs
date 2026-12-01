use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{fs, io::{self, Read}, path::Path, time::Duration};

const APPLICATION_ID: i32 = 0x544B4F54; // TKOT
pub const FILENAME: &str = "takeout-manifest.sqlite";

pub fn db_error(error: rusqlite::Error) -> io::Error {
    io::Error::other(format!("SQLite manifest: {error}"))
}

pub fn open(output: &Path) -> io::Result<Connection> {
    let path = output.join(FILENAME);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err(io::Error::other("Manifest path is not a regular file"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut db = Connection::open(path).map_err(db_error)?;
    db.busy_timeout(Duration::from_secs(30)).map_err(db_error)?;
    db.pragma_update(None, "synchronous", "FULL").map_err(db_error)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
    let id: i32 = tx.pragma_query_value(None, "application_id", |row| row.get(0)).map_err(db_error)?;
    let version: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(db_error)?;
    if id == 0 && version == 0 {
        let objects: i64 = tx.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0)).map_err(db_error)?;
        if objects != 0 {
            return Err(io::Error::other("File is not a Takeout manifest"));
        }
        tx.execute_batch(
            "CREATE TABLE copies (
                destination TEXT PRIMARY KEY NOT NULL,
                source_root TEXT NOT NULL,
                source_path TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                verified INTEGER NOT NULL CHECK (verified IN (0, 1))
            );",
        ).map_err(db_error)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID).map_err(db_error)?;
        tx.pragma_update(None, "user_version", 1).map_err(db_error)?;
    } else if id != APPLICATION_ID || !matches!(version, 1 | 2) {
        return Err(io::Error::other("Unsupported Takeout manifest"));
    }
    if version < 2 {
        tx.execute_batch("ALTER TABLE copies ADD COLUMN output_sha256 TEXT;
                          ALTER TABLE copies ADD COLUMN capture_date INTEGER;").map_err(db_error)?;
        tx.pragma_update(None, "user_version", 2).map_err(db_error)?;
    }
    tx.commit().map_err(db_error)?;
    Ok(db)
}

pub fn open_read_only(output: &Path) -> io::Result<(Connection, i32)> {
    let path = output.join(FILENAME);
    if !fs::symlink_metadata(&path)?.file_type().is_file() {
        return Err(io::Error::other("Manifest path is not a regular file"));
    }
    let mut header = [0; 20];
    fs::File::open(&path)?.read_exact(&mut header)?;
    // WAL readers can create or change shared-memory files even with a read-only connection.
    if header[18..20] != [1, 1] {
        return Err(io::Error::other("Verification requires a rollback-journal manifest"));
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .map_err(db_error)?;
    let id: i32 = db.pragma_query_value(None, "application_id", |row| row.get(0)).map_err(db_error)?;
    let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(db_error)?;
    if id != APPLICATION_ID || !matches!(version, 1 | 2) {
        return Err(io::Error::other("Unsupported Takeout manifest"));
    }
    Ok((db, version))
}

pub struct RegisteredCopy {
    pub source: String,
    pub destination: String,
    pub sha256: String,
    pub album_target: bool,
}

pub fn chronological(db: &Connection, root: &str) -> io::Result<Vec<RegisteredCopy>> {
    let has_memberships: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'album_memberships' AND type = 'table')",
        [], |row| row.get(0),
    ).map_err(db_error)?;
    let targets = if has_memberships {
        "EXISTS(SELECT 1 FROM album_memberships WHERE chronological_destination = copies.destination)"
    } else {
        "0"
    };
    let mut query = db.prepare(&format!(
        "SELECT source_path, destination, sha256, {targets} FROM copies
         WHERE source_root = ?1 AND destination NOT LIKE 'Albums/%' ORDER BY destination"
    )).map_err(db_error)?;
    let rows = query.query_map([root], |row| Ok(RegisteredCopy {
        source: row.get(0)?, destination: row.get(1)?, sha256: row.get(2)?, album_target: row.get(3)?,
    })).map_err(db_error)?;
    rows.collect::<Result<_, _>>().map_err(db_error)
}

pub struct Entry<'a> {
    pub source_root: &'a str,
    pub source_path: &'a str,
    pub destination: &'a str,
    pub sha256: &'a str,
}

pub struct OutputHash {
    pub sha256: String,
    pub capture_date: Option<i64>,
}

impl Entry<'_> {
    pub fn reserve(&self, db: &mut Connection, reference: Option<&str>, destination_exists: impl FnOnce() -> io::Result<bool>, prepare: impl FnOnce() -> io::Result<Option<OutputHash>>) -> io::Result<Option<OutputHash>> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
        let existing = tx.query_row(
            "SELECT source_root, source_path, sha256, output_sha256, capture_date FROM copies WHERE destination = ?1",
            [self.destination],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?, row.get(4)?)),
        ).optional().map_err(db_error)?;
        if let Some(chronological) = reference {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS album_memberships (
                    album_destination TEXT PRIMARY KEY NOT NULL REFERENCES copies(destination),
                    chronological_destination TEXT NOT NULL REFERENCES copies(destination)
                );",
            ).map_err(db_error)?;
            if existing.is_some() {
                let target: Option<String> = tx.query_row(
                    "SELECT chronological_destination FROM album_memberships WHERE album_destination = ?1",
                    [self.destination],
                    |row| row.get(0),
                ).optional().map_err(db_error)?;
                if target.as_deref() != Some(chronological) {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                        "A different manifest entry already exists for this album destination"));
                }
            }
        }
        let final_hash = if let Some((root, path, sha256, output, capture_date)) = existing {
            if root != self.source_root || path != self.source_path || sha256 != self.sha256 {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "A different manifest entry already exists for this destination"));
            }
            output.map(|sha256| OutputHash { sha256, capture_date })
        } else {
            if !self.destination.starts_with("Albums/") {
                let other: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM copies WHERE source_root = ?1 AND source_path = ?2
                     AND destination NOT LIKE 'Albums/%')",
                    params![self.source_root, self.source_path], |row| row.get(0),
                ).map_err(db_error)?;
                if other {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                        "A chronological path was already registered for this source; rerun to reload the manifest"));
                }
            }
            if destination_exists()? {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Destination already exists and is not registered"));
            }
            let output = prepare()?;
            // Commit intent before publication so a restart can recover the publish/commit gap.
            tx.execute(
                "INSERT INTO copies (destination, source_root, source_path, sha256, verified, output_sha256, capture_date)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
                params![self.destination, self.source_root, self.source_path, self.sha256,
                    output.as_ref().map(|hash| &hash.sha256), output.as_ref().and_then(|hash| hash.capture_date)],
            ).map_err(db_error)?;
            if let Some(chronological) = reference {
                tx.execute(
                    "INSERT INTO album_memberships VALUES (?1, ?2)",
                    params![self.destination, chronological],
                ).map_err(db_error)?;
            }
            output
        };
        tx.commit().map_err(db_error)?;
        Ok(final_hash)
    }

    pub fn finish(&self, db: &mut Connection, publish: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db_error)?;
        let copied = publish()?;
        tx.execute("UPDATE copies SET verified = 1 WHERE destination = ?1 AND verified = 0", [self.destination]).map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(copied)
    }
}
