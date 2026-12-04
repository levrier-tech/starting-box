//! What the service remembers, in one SQLite file.
//!
//! An account is a person as a brig·id server presents them here: the pair of
//! that server and the identifier it gives, never the identifier alone. Its
//! identities are the ones the person chose to show, as they were at the last
//! sign-in.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension as _, params};
use sha2::{Digest as _, Sha256};

const FILE_NAME: &str = "via.sqlite3";

/// How long someone stays signed in on a browser.
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;

/// Each entry is applied once, in order; the database records how many it
/// has. An entry is never edited once released: a change is a new entry.
const MIGRATIONS: [&str; 1] = ["
    CREATE TABLE accounts (
        id         INTEGER PRIMARY KEY,
        issuer     TEXT NOT NULL,
        subject    TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        UNIQUE (issuer, subject)
    ) STRICT;

    CREATE TABLE identities (
        account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
        subject    TEXT NOT NULL,
        position   INTEGER NOT NULL,
        name       TEXT,
        icon       TEXT,
        color      TEXT,
        PRIMARY KEY (account_id, subject)
    ) STRICT, WITHOUT ROWID;

    CREATE TABLE sessions (
        token_hash BLOB PRIMARY KEY,
        account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
        expires_at INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
"];

/// One identity of a person, as their brig·id server presents it here. The
/// name, icon and colour are missing when the server shows one identity at a
/// time: it then says nothing of what the identity looks like.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The identifier of this identity here; another service sees another.
    pub subject: String,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

pub struct Store {
    connection: Mutex<Connection>,
}

pub type Result<T> = rusqlite::Result<T>;

impl Store {
    /// Opens the database of `data_dir`, creating it at the first start.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or brought up to date.
    pub fn open(data_dir: &Path) -> Result<Self> {
        let connection = Connection::open(data_dir.join(FILE_NAME))?;
        // Readers are not blocked by a writer, and a write survives a power
        // cut once it is acknowledged.
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(connection)
    }

    /// A database that lives as long as the value, for tests.
    ///
    /// # Errors
    ///
    /// When SQLite cannot create it.
    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut connection: Connection) -> Result<Self> {
        connection.pragma_update(None, "foreign_keys", true)?;
        let done: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        // The version of a database is how many migrations it went through.
        for (version, migration) in (1u32..).zip(MIGRATIONS) {
            if version <= done {
                continue;
            }
            let transaction = connection.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", version)?;
            transaction.commit()?;
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        // A panic while the lock was held leaves no half-written state
        // behind: every write is a transaction.
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Records a sign-in: the account is created the first time, its
    /// identities become exactly `identities`, and a session starts. Returns
    /// the session's token, which is kept nowhere else.
    ///
    /// # Errors
    ///
    /// When the database refuses the write.
    pub fn sign_in(
        &self,
        issuer: &str,
        subject: &str,
        identities: &[Identity],
        now: i64,
    ) -> Result<String> {
        let token = random_token();
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
        let account: i64 = transaction.query_row(
            "INSERT INTO accounts (issuer, subject, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (issuer, subject) DO UPDATE SET issuer = excluded.issuer
             RETURNING id",
            params![issuer, subject, now],
            |row| row.get(0),
        )?;
        transaction.execute("DELETE FROM identities WHERE account_id = ?1", [account])?;
        for (position, identity) in (0u32..).zip(identities) {
            transaction.execute(
                "INSERT INTO identities (account_id, subject, position, name, icon, color)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    account,
                    identity.subject,
                    position,
                    identity.name,
                    identity.icon,
                    identity.color
                ],
            )?;
        }
        transaction.execute(
            "INSERT INTO sessions (token_hash, account_id, expires_at) VALUES (?1, ?2, ?3)",
            params![hash(&token), account, now + SESSION_SECONDS],
        )?;
        transaction.commit()?;
        Ok(token)
    }

    /// The identities of the person a session belongs to, in the order their
    /// server gave them; `None` when the session does not exist or has ended.
    ///
    /// # Errors
    ///
    /// When the database cannot be read.
    pub fn identities(&self, token: &str, now: i64) -> Result<Option<Vec<Identity>>> {
        let connection = self.connection();
        let account: Option<i64> = connection
            .query_row(
                "SELECT account_id FROM sessions WHERE token_hash = ?1 AND expires_at > ?2",
                params![hash(token), now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(account) = account else {
            return Ok(None);
        };
        let mut statement = connection.prepare(
            "SELECT subject, name, icon, color FROM identities
             WHERE account_id = ?1 ORDER BY position",
        )?;
        let identities = statement
            .query_map([account], |row| {
                Ok(Identity {
                    subject: row.get(0)?,
                    name: row.get(1)?,
                    icon: row.get(2)?,
                    color: row.get(3)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok(Some(identities))
    }

    /// Ends a session. Ending one that does not exist changes nothing.
    ///
    /// # Errors
    ///
    /// When the database refuses the write.
    pub fn sign_out(&self, token: &str) -> Result<()> {
        self.connection()
            .execute("DELETE FROM sessions WHERE token_hash = ?1", [hash(token)])?;
        Ok(())
    }
}

/// 256 random bits, as text that fits in a cookie or an address.
///
/// # Panics
///
/// When the system gives no randomness: nothing safe can be done then.
#[must_use]
pub fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A session is stored as the hash of its token: reading the database does
/// not give anyone a session.
fn hash(token: &str) -> [u8; 32] {
    Sha256::digest(token).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(subject: &str, name: &str) -> Identity {
        Identity {
            subject: subject.to_owned(),
            name: Some(name.to_owned()),
            icon: Some("icon:ph:leaf".to_owned()),
            color: Some("amber".to_owned()),
        }
    }

    #[test]
    fn a_session_gives_the_identities_in_their_order() {
        let store = Store::in_memory().unwrap();
        let shown = [identity("b", "Work"), identity("a", "Home")];
        let token = store
            .sign_in("https://id.example", "person", &shown, 100)
            .unwrap();
        assert_eq!(store.identities(&token, 101).unwrap().unwrap(), shown);
    }

    #[test]
    fn a_session_ends_after_its_time_or_when_asked() {
        let store = Store::in_memory().unwrap();
        let token = store
            .sign_in("https://id.example", "person", &[], 100)
            .unwrap();
        assert!(
            store
                .identities(&token, 100 + SESSION_SECONDS - 1)
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .identities(&token, 100 + SESSION_SECONDS)
                .unwrap()
                .is_none()
        );

        let token = store
            .sign_in("https://id.example", "person", &[], 100)
            .unwrap();
        store.sign_out(&token).unwrap();
        store.sign_out(&token).unwrap();
        assert!(store.identities(&token, 101).unwrap().is_none());
        assert!(store.identities("never given", 101).unwrap().is_none());
    }

    #[test]
    fn signing_in_again_replaces_what_was_shown() {
        let store = Store::in_memory().unwrap();
        let first = store
            .sign_in(
                "https://id.example",
                "person",
                &[identity("a", "Home"), identity("b", "Work")],
                100,
            )
            .unwrap();
        let second = store
            .sign_in(
                "https://id.example",
                "person",
                &[identity("b", "Office")],
                200,
            )
            .unwrap();
        assert_ne!(first, second);
        // Both sessions are the same person's: both see the latest choice.
        for token in [first, second] {
            assert_eq!(
                store.identities(&token, 201).unwrap().unwrap(),
                [identity("b", "Office")]
            );
        }
    }

    #[test]
    fn the_same_identifier_on_two_servers_is_two_people() {
        let store = Store::in_memory().unwrap();
        let one = store
            .sign_in(
                "https://one.example",
                "person",
                &[identity("a", "Home")],
                100,
            )
            .unwrap();
        let two = store
            .sign_in(
                "https://two.example",
                "person",
                &[identity("z", "Else")],
                100,
            )
            .unwrap();
        assert_eq!(
            store.identities(&one, 101).unwrap().unwrap(),
            [identity("a", "Home")]
        );
        assert_eq!(
            store.identities(&two, 101).unwrap().unwrap(),
            [identity("z", "Else")]
        );
    }

    #[test]
    fn the_token_is_not_what_the_database_holds() {
        let store = Store::in_memory().unwrap();
        let token = store
            .sign_in("https://id.example", "person", &[], 100)
            .unwrap();
        let stored: Vec<u8> = store
            .connection()
            .query_row("SELECT token_hash FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stored, hash(&token));
        assert_ne!(stored, token.as_bytes());
    }

    #[test]
    fn ended_sessions_are_removed_at_the_next_sign_in() {
        let store = Store::in_memory().unwrap();
        store
            .sign_in("https://id.example", "person", &[], 100)
            .unwrap();
        store
            .sign_in("https://id.example", "person", &[], 100 + SESSION_SECONDS)
            .unwrap();
        let sessions: i64 = store
            .connection()
            .query_row("SELECT count(*) FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sessions, 1);
    }

    #[test]
    fn the_database_is_kept_between_two_starts() {
        let dir = std::env::temp_dir().join(format!("via-store-{}", random_token()));
        std::fs::create_dir(&dir).unwrap();
        let token = {
            let store = Store::open(&dir).unwrap();
            store
                .sign_in(
                    "https://id.example",
                    "person",
                    &[identity("a", "Home")],
                    100,
                )
                .unwrap()
        };
        let store = Store::open(&dir).unwrap();
        assert_eq!(
            store.identities(&token, 101).unwrap().unwrap(),
            [identity("a", "Home")]
        );
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
