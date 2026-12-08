//! Whether a credential is working.
//!
//! Every use is noted: a success, or a failure. A check that runs every few
//! minutes judges each credential for each slot it serves from its recent
//! uses, and when where it stands changes, says so on the event bus:
//! [`Stopped`], [`Degraded`] or [`Recovered`]. One announcement per change,
//! never one per failure.
//!
//! | It stands | When |
//! |---|---|
//! | down | the provider refused it, or [`DOWN_AFTER`] uses failed in a row |
//! | silent | nothing succeeded for half again the slot's expected interval (said of the slot's last credential to succeed) |
//! | degraded | [`DEGRADED_AFTER`] failed in a row, or [`DEGRADED_AMONG`] of the last [`RECENT`] |
//! | working | otherwise |

use chrono::{DateTime, SecondsFormat, Utc};
use laterite_core::events::{Event, Events};
use laterite_core::query::{bind_values, build};
use laterite_core::sea_query::{self, Expr, Query};
use laterite_core::sqlx;
use laterite_core::{AnyRowExt, Db};
use serde::{Deserialize, Serialize};

use crate::registry::SlotReg;
use crate::schema::{VaultBindings as Bindings, VaultHealth as Health, VaultItems as Items};
use crate::VaultError;

/// Failures in a row that make a credential down.
pub const DOWN_AFTER: i64 = 3;
/// Failures in a row that make it degraded.
pub const DEGRADED_AFTER: i64 = 2;
/// How many of its last uses are kept.
pub const RECENT: usize = 10;
/// Failures among the last [`RECENT`] uses that make it degraded.
pub const DEGRADED_AMONG: usize = 3;

/// Where a credential stands for a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Standing {
    /// Its uses succeed.
    Working,
    /// Some of its recent uses failed.
    Degraded,
    /// It is refused, or keeps failing.
    Down,
    /// Nothing has succeeded for longer than the slot expects.
    Silent,
}

impl Standing {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Standing::Working => "ok",
            Standing::Degraded => "degraded",
            Standing::Down => "down",
            Standing::Silent => "silent",
        }
    }

    fn stored(text: &str) -> Self {
        match text {
            "degraded" => Standing::Degraded,
            "down" => Standing::Down,
            "silent" => Standing::Silent,
            _ => Standing::Working,
        }
    }
}

macro_rules! health_event {
    ($(#[$doc:meta])* $name:ident, $key:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub struct $name {
            /// The slot's code.
            pub slot: String,
            /// The slot's name, as an administrator reads it.
            pub used_for: String,
            /// The credential's label.
            pub credential: String,
            /// Why it stands where it does.
            pub reason: String,
            /// The slot and the credential together: what the change is about.
            pub subject: String,
        }

        impl Event for $name {
            const NAME: &'static str = $key;
        }
    };
}

health_event!(
    /// A credential went down or silent.
    Stopped,
    "rainmill.vault.credential_stopped"
);
health_event!(
    /// Some of a credential's recent uses failed.
    Degraded,
    "rainmill.vault.credential_degraded"
);
health_event!(
    /// A credential that was down, silent or degraded is working again.
    Recovered,
    "rainmill.vault.credential_recovered"
);

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Notes one use of a credential for a slot: `ok`, or a failure.
pub(crate) async fn note(db: &Db, item_id: i64, slot: &str, ok: bool) -> Result<(), VaultError> {
    let (sql, values) = build(
        db.backend,
        Query::select()
            .columns([Health::Id, Health::Streak, Health::Recent])
            .from(Health::Table)
            .and_where(Expr::col(Health::ItemId).eq(item_id))
            .and_where(Expr::col(Health::Slot).eq(slot))
            .to_owned(),
    );
    let row = bind_values(sqlx::query(&sql), values)
        .fetch_optional(&db.pool)
        .await?;
    let (id, streak, recent) = match &row {
        Some(row) => (
            Some(row.get_int("id")?),
            row.get_int("streak")?,
            row.get_text("recent")?,
        ),
        None => (None, 0, String::new()),
    };
    let streak = if ok { 0 } else { streak + 1 };
    let mut recent: Vec<char> = recent.chars().collect();
    recent.push(if ok { 's' } else { 'f' });
    let from = recent.len().saturating_sub(RECENT);
    let recent: String = recent[from..].iter().collect();
    let at = now();
    let stamp = if ok {
        Health::LastSuccessAt
    } else {
        Health::LastFailureAt
    };
    let (sql, values) = match id {
        Some(id) => build(
            db.backend,
            Query::update()
                .table(Health::Table)
                .value(Health::Streak, streak)
                .value(Health::Recent, recent)
                .value(stamp, at)
                .and_where(Expr::col(Health::Id).eq(id))
                .to_owned(),
        ),
        None => build(
            db.backend,
            Query::insert()
                .into_table(Health::Table)
                .columns([
                    sea_query::IntoIden::into_iden(Health::ItemId),
                    sea_query::IntoIden::into_iden(Health::Slot),
                    sea_query::IntoIden::into_iden(Health::Streak),
                    sea_query::IntoIden::into_iden(Health::Recent),
                    sea_query::IntoIden::into_iden(stamp),
                    sea_query::IntoIden::into_iden(Health::State),
                    sea_query::IntoIden::into_iden(Health::StateSince),
                ])
                .values_panic([
                    item_id.into(),
                    slot.into(),
                    streak.into(),
                    recent.into(),
                    at.clone().into(),
                    Standing::Working.as_str().into(),
                    at.into(),
                ])
                .to_owned(),
        ),
    };
    bind_values(sqlx::query(&sql), values)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Where one credential stands for one slot, as last judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    /// The credential's row id.
    pub item_id: i64,
    /// The slot's code.
    pub slot: String,
    /// Where it stands.
    pub standing: Standing,
    /// Why, in a few words; empty while it has only ever worked.
    pub reason: String,
    /// Since when, in UTC.
    pub since: String,
}

/// Where every credential stands for every slot it has been used for.
pub async fn standings(db: &Db) -> Result<Vec<Judged>, VaultError> {
    let (sql, values) = build(
        db.backend,
        Query::select()
            .columns([
                Health::ItemId,
                Health::Slot,
                Health::State,
                Health::Reason,
                Health::StateSince,
            ])
            .from(Health::Table)
            .to_owned(),
    );
    let rows = bind_values(sqlx::query(&sql), values)
        .fetch_all(&db.pool)
        .await?;
    let mut out = Vec::new();
    for row in &rows {
        out.push(Judged {
            item_id: row.get_int("item_id")?,
            slot: row.get_text("slot")?,
            standing: Standing::stored(&row.get_text("state")?),
            reason: row.get_text_opt("reason")?.unwrap_or_default(),
            since: row.get_text("state_since")?,
        });
    }
    Ok(out)
}

/// What the check knows of one credential for one slot.
struct Seen<'a> {
    streak: i64,
    recent: &'a str,
    refused: bool,
    last_success: Option<DateTime<Utc>>,
    expected: Option<std::time::Duration>,
}

/// Where a credential stands, and why.
fn judge(seen: &Seen<'_>, now: DateTime<Utc>) -> (Standing, String) {
    if seen.refused {
        return (Standing::Down, "the provider refused it".to_string());
    }
    if seen.streak >= DOWN_AFTER {
        return (
            Standing::Down,
            format!("{} uses failed in a row", seen.streak),
        );
    }
    if let (Some(expected), Some(last)) = (seen.expected, seen.last_success) {
        let allowed = chrono::Duration::from_std(expected + expected / 2).unwrap_or_default();
        if now - last > allowed {
            return (
                Standing::Silent,
                format!(
                    "nothing has succeeded since {}",
                    last.format("%Y-%m-%d %H:%M UTC")
                ),
            );
        }
    }
    if seen.streak >= DEGRADED_AFTER {
        return (
            Standing::Degraded,
            format!("{} uses failed in a row", seen.streak),
        );
    }
    let failed = seen.recent.chars().filter(|c| *c == 'f').count();
    if failed >= DEGRADED_AMONG {
        return (
            Standing::Degraded,
            format!(
                "{failed} of its last {} uses failed",
                seen.recent.chars().count()
            ),
        );
    }
    (Standing::Working, "its uses succeed".to_string())
}

/// Judges every credential attached to a slot and announces each change of
/// standing; returns how many changed.
pub async fn check(db: &Db, events: &Events, slots: &[SlotReg]) -> Result<usize, VaultError> {
    let (sql, values) = build(
        db.backend,
        Query::select()
            .columns([
                (Health::Table, Health::Id),
                (Health::Table, Health::Slot),
                (Health::Table, Health::Streak),
                (Health::Table, Health::Recent),
                (Health::Table, Health::LastSuccessAt),
                (Health::Table, Health::State),
            ])
            .expr_as(
                Expr::col((Items::Table, Items::Label)),
                sea_query::Alias::new("label"),
            )
            .expr_as(
                Expr::col((Items::Table, Items::State)),
                sea_query::Alias::new("item_state"),
            )
            .from(Health::Table)
            .inner_join(
                Items::Table,
                Expr::col((Items::Table, Items::Id)).equals((Health::Table, Health::ItemId)),
            )
            .inner_join(
                Bindings::Table,
                Expr::col((Bindings::Table, Bindings::ItemId))
                    .equals((Health::Table, Health::ItemId))
                    .and(
                        Expr::col((Bindings::Table, Bindings::Slot))
                            .equals((Health::Table, Health::Slot)),
                    ),
            )
            .to_owned(),
    );
    let rows = bind_values(sqlx::query(&sql), values)
        .fetch_all(&db.pool)
        .await?;
    let at = Utc::now();
    let mut changed = 0;
    // A pooled slot's credentials take turns, so one of them resting is not
    // silence: the slot is silent when its most recent success is old, and
    // that is said of the credential that last succeeded.
    let mut latest: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for row in &rows {
        if let Some(last) = row.get_text_opt("last_success_at")? {
            let slot = row.get_text("slot")?;
            if latest.get(&slot).is_none_or(|known| &last > known) {
                latest.insert(slot, last);
            }
        }
    }
    for row in &rows {
        let slot = row.get_text("slot")?;
        let reg = slots.iter().find(|s| s.code == slot);
        let recent = row.get_text("recent")?;
        let seen = Seen {
            streak: row.get_int("streak")?,
            recent: &recent,
            refused: row.get_text("item_state")? == "failing",
            last_success: row
                .get_text_opt("last_success_at")?
                .filter(|t| latest.get(&slot) == Some(t))
                .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
                .map(|t| t.with_timezone(&Utc)),
            expected: reg.and_then(|r| r.expected),
        };
        let was = Standing::stored(&row.get_text("state")?);
        let (stands, reason) = judge(&seen, at);
        if stands == was {
            continue;
        }
        let (sql, values) = build(
            db.backend,
            Query::update()
                .table(Health::Table)
                .value(Health::State, stands.as_str())
                .value(Health::StateSince, now())
                .value(Health::Reason, reason.clone())
                .and_where(Expr::col(Health::Id).eq(row.get_int("id")?))
                .to_owned(),
        );
        bind_values(sqlx::query(&sql), values)
            .execute(&db.pool)
            .await?;
        changed += 1;
        let credential = row.get_text("label")?;
        let used_for = reg
            .map(|r| r.label.source().to_string())
            .unwrap_or_else(|| slot.clone());
        let subject = format!("{slot}/{credential}");
        match stands {
            Standing::Down | Standing::Silent => {
                events
                    .emit(&Stopped {
                        slot,
                        used_for,
                        credential,
                        reason,
                        subject,
                    })
                    .await
            }
            Standing::Degraded => {
                events
                    .emit(&Degraded {
                        slot,
                        used_for,
                        credential,
                        reason,
                        subject,
                    })
                    .await
            }
            Standing::Working => {
                events
                    .emit(&Recovered {
                        slot,
                        used_for,
                        credential,
                        reason,
                        subject,
                    })
                    .await
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(streak: i64, recent: &str) -> Seen<'_> {
        Seen {
            streak,
            recent,
            refused: false,
            last_success: None,
            expected: None,
        }
    }

    #[test]
    fn a_credential_is_judged_from_its_recent_uses() {
        let now = Utc::now();
        assert_eq!(judge(&seen(0, "sssss"), now).0, Standing::Working);
        assert_eq!(
            judge(&seen(1, "ssssf"), now).0,
            Standing::Working,
            "one failure is noise"
        );
        assert_eq!(judge(&seen(2, "sssff"), now).0, Standing::Degraded);
        assert_eq!(judge(&seen(3, "ssfff"), now).0, Standing::Down);
        assert_eq!(
            judge(&seen(0, "fsfssfssss"), now).0,
            Standing::Degraded,
            "three of the last ten, never two in a row"
        );
        let refused = Seen {
            refused: true,
            ..seen(0, "s")
        };
        assert_eq!(judge(&refused, now).0, Standing::Down);
    }

    #[test]
    fn a_slot_that_expects_a_use_notices_silence() {
        let now = Utc::now();
        let day = std::time::Duration::from_secs(24 * 3600);
        let quiet = |hours: i64| Seen {
            last_success: Some(now - chrono::Duration::hours(hours)),
            expected: Some(day),
            ..seen(0, "s")
        };
        assert_eq!(
            judge(&quiet(30), now).0,
            Standing::Working,
            "within half again"
        );
        assert_eq!(judge(&quiet(37), now).0, Standing::Silent);
        let unexpected = Seen {
            expected: None,
            ..quiet(500)
        };
        assert_eq!(
            judge(&unexpected, now).0,
            Standing::Working,
            "nothing is expected of it"
        );
    }
}
