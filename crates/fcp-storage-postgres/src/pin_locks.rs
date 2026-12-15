//! Wrong PINs counted across calls and the locks they make, for a voicemail
//! mailbox (`voicemail_pin_locks`) and a user's hoteling PIN
//! (`user_pin_locks`), each lock kept in the sign-in lockout history
//! (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.3, §2.8, migrations 175 and 178).

use anyhow::Result;
use chrono::{DateTime, Utc};
use fcp_core::voicemail_pin::PinLock;
use fcp_core::TenantId;
use sqlx::Row;
use std::str::FromStr;
use std::time::SystemTime;

use crate::PostgresStorage;

/// The numbers (or phones) kept with a lock's wrong PINs.
const CALLERS_KEPT: usize = 10;

/// Whose PIN it is.
#[derive(Clone, Copy)]
pub(crate) enum PinOwner<'a> {
    Mailbox(&'a str),
    User(&'a str),
}

impl<'a> PinOwner<'a> {
    fn table(self) -> &'static str {
        match self {
            Self::Mailbox(_) => "voicemail_pin_locks",
            Self::User(_) => "user_pin_locks",
        }
    }
    fn key_column(self) -> &'static str {
        match self {
            Self::Mailbox(_) => "mailbox_id",
            Self::User(_) => "user_id",
        }
    }
    fn id(self) -> &'a str {
        match self {
            Self::Mailbox(id) | Self::User(id) => id,
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Mailbox(_) => "voicemail_pin",
            Self::User(_) => "hoteling_pin",
        }
    }
}

/// A lock row as a lock.
pub(crate) fn lock_from_row(row: &sqlx::postgres::PgRow) -> PinLock {
    let at = |name: &str| {
        row.try_get::<Option<DateTime<Utc>>, _>(name)
            .ok()
            .flatten()
            .map(SystemTime::from)
    };
    PinLock {
        failed_attempts: row.get::<i32, _>("failed_attempts").max(0) as u32,
        locked: row.get("locked"),
        locked_at: at("locked_at"),
        locked_until: at("locked_until"),
        last_caller: row.try_get("last_caller").ok().flatten(),
    }
}

const LOCK_COLUMNS: &str = "failed_attempts, locked, locked_at, locked_until, last_caller";

impl PostgresStorage {
    pub(crate) async fn pin_lock_of(&self, owner: PinOwner<'_>) -> Result<Option<PinLock>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LOCK_COLUMNS} FROM {} WHERE {} = $1",
            owner.table(),
            owner.key_column()
        )))
        .bind(owner.id())
        .fetch_optional(self.reads())
        .await?;
        Ok(row.map(|r| lock_from_row(&r)))
    }

    /// Count a wrong PIN under a row lock, so nodes agree; at
    /// `max_failed_attempts` the owner is locked and the lockout kept in
    /// the history in the same transaction.
    pub(crate) async fn pin_failure(
        &self,
        tenant: &TenantId,
        owner: PinOwner<'_>,
        caller: Option<&str>,
        max_failed_attempts: u32,
        lockout_secs: u64,
    ) -> Result<PinLock> {
        let (table, key) = (owner.table(), owner.key_column());
        let mut tx = self.writes().begin().await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} ({key}, tenant_id) VALUES ($1, $2)
             ON CONFLICT ({key}) DO NOTHING"
        )))
        .bind(owner.id())
        .bind(tenant.to_string())
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LOCK_COLUMNS}, callers FROM {table} WHERE {key} = $1 FOR UPDATE"
        )))
        .bind(owner.id())
        .fetch_one(&mut *tx)
        .await?;
        let mut lock = lock_from_row(&row);
        let mut callers: Vec<String> = row.try_get("callers").unwrap_or_default();
        let now = SystemTime::now();
        if lock.locked && !lock.is_locked(now) {
            // The lock ran out: a clean count, as an account auto-unlocks.
            lock = Default::default();
            callers.clear();
        }
        let mut locked_now = false;
        if !lock.locked {
            lock.failed_attempts += 1;
            if lock.failed_attempts >= max_failed_attempts.max(1) {
                lock.locked = true;
                lock.locked_at = Some(now);
                lock.locked_until =
                    (lockout_secs > 0).then(|| now + std::time::Duration::from_secs(lockout_secs));
                locked_now = true;
            }
        }
        if let Some(caller) = caller.filter(|c| !c.is_empty()) {
            callers.retain(|c| c != caller);
            callers.push(caller.to_string());
            if callers.len() > CALLERS_KEPT {
                callers.drain(..callers.len() - CALLERS_KEPT);
            }
        }
        lock.last_caller = caller.map(str::to_string).or(lock.last_caller);
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET failed_attempts = $2, locked = $3, locked_at = $4,
                    locked_until = $5, last_failed_at = now(), last_caller = $6, callers = $7
              WHERE {key} = $1"
        )))
        .bind(owner.id())
        .bind(lock.failed_attempts.min(i32::MAX as u32) as i32)
        .bind(lock.locked)
        .bind(lock.locked_at.map(DateTime::<Utc>::from))
        .bind(lock.locked_until.map(DateTime::<Utc>::from))
        .bind(&lock.last_caller)
        .bind(&callers)
        .execute(&mut *tx)
        .await?;
        if locked_now {
            // Who: the mailbox's extension and owner, or the user.
            let who = match owner {
                PinOwner::Mailbox(id) => {
                    sqlx::query(
                        "SELECT extension AS name, user_id FROM voicemail_mailboxes WHERE id = $1",
                    )
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?
                }
                PinOwner::User(id) => {
                    sqlx::query("SELECT username AS name, id AS user_id FROM users WHERE id = $1")
                        .bind(id)
                        .fetch_optional(&mut *tx)
                        .await?
                }
            };
            let (name, user_id) = match who {
                Some(row) => {
                    let name: Option<String> = row.try_get("name").ok();
                    let user: Option<String> = row.try_get("user_id").ok();
                    (
                        name,
                        user.and_then(|u| fcp_core::UserId::from_str(&u).ok())
                            .map(|u| *u.as_uuid()),
                    )
                }
                None => (None, None),
            };
            sqlx::query(
                "INSERT INTO sign_in_lockouts
                     (kind, tenant_id, user_id, username, source_ips, attempts,
                      locked_at, locked_until, subject_ref)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(owner.kind())
            .bind(*tenant.as_uuid())
            .bind(user_id)
            .bind(name)
            .bind(&callers)
            .bind(lock.failed_attempts.min(i32::MAX as u32) as i32)
            .bind(lock.locked_at.map(DateTime::<Utc>::from))
            .bind(lock.locked_until.map(DateTime::<Utc>::from))
            .bind(owner.id())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(lock)
    }

    /// Forget the wrong PINs and lift the lock, its history marked lifted
    /// by `by`: whether it was locked.
    pub(crate) async fn clear_pin_lock_of(
        &self,
        owner: PinOwner<'_>,
        by: Option<&str>,
    ) -> Result<bool> {
        let mut tx = self.writes().begin().await?;
        let was: Option<bool> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {} WHERE {} = $1
             RETURNING locked AND (locked_until IS NULL OR locked_until > now())",
            owner.table(),
            owner.key_column()
        )))
        .bind(owner.id())
        .fetch_optional(&mut *tx)
        .await?;
        if was == Some(true) {
            sqlx::query(
                "UPDATE sign_in_lockouts SET unlocked_at = now(), unlocked_by = $3
                  WHERE kind = $1 AND subject_ref = $2 AND unlocked_at IS NULL
                    AND (locked_until IS NULL OR locked_until > now())",
            )
            .bind(owner.kind())
            .bind(owner.id())
            .bind(by)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(was.unwrap_or(false))
    }

    pub(crate) async fn list_pin_locks_of(
        &self,
        tenant: &TenantId,
        users: bool,
    ) -> Result<Vec<(String, PinLock)>> {
        let owner = if users {
            PinOwner::User("")
        } else {
            PinOwner::Mailbox("")
        };
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {key} AS owner, {LOCK_COLUMNS} FROM {table}
              WHERE tenant_id = $1 ORDER BY {key}",
            key = owner.key_column(),
            table = owner.table()
        )))
        .bind(tenant.to_string())
        .fetch_all(self.reads())
        .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get::<String, _>("owner"), lock_from_row(r)))
            .collect())
    }
}
