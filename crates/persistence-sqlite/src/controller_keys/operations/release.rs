//! Release of a restore hold for one project (ADR 0056). The hold is never removed. The
//! project Owner confirms one exact reconciliation; anything this controller still knows to
//! be unfinished, uncertain or unconfirmed refuses the release.
use super::*;
use crate::controller_keys::{ControllerKey, github_app, worker_auth::aws_fargate::execution};
use rolvya_domain::ids::ProjectId;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};

/// What the Owner confirms and Rolvya cannot check: nothing was started, spent or written
/// for this project after the backup that this controller does not know about.
const STATEMENT: &str = "no_unrecorded_external_effects_after_backup";
const MAX_HOLDS: i64 = 64;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeldRestore {
    pub restore: String,
    pub backup: String,
    manifest: String,
    /// When the restored backup was started. Later external effects are not recorded here.
    pub backup_at: Option<i64>,
    pub restored_at: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct Check {
    pub name: &'static str,
    pub total: i64,
    pub open: i64,
}
/// The exact reconciliation. Its digest is what the Owner proves; any later change of the
/// project's work, money or publications gives another digest.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Reconciliation {
    format: u32,
    project: String,
    pub restores: Vec<HeldRestore>,
    pub checks: Vec<Check>,
    /// The newest record of each history the checks depend on.
    history: [i64; 5],
    statement: &'static str,
}
impl Reconciliation {
    pub(crate) fn open(&self) -> bool {
        self.checks.iter().any(|c| c.open != 0)
    }
    /// The newest hold, which names this release.
    pub(crate) fn restore(&self) -> &str {
        self.restores.last().map_or("", |r| &r.restore)
    }
    fn text(&self) -> Result<String, OperationError> {
        serde_json::to_string(self).map_err(|_| OperationError::Integrity)
    }
    pub(crate) fn digest(&self) -> Result<String, OperationError> {
        Ok(hex(&Sha256::digest(self.text()?)))
    }
}
/// The current reconciliation of a held project; `None` when it is not held.
pub(crate) async fn reconcile(
    c: &mut SqliteConnection,
    key: &ControllerKey,
    project: &ProjectId,
) -> Result<Option<Reconciliation>, OperationError> {
    let p = project.as_str();
    let rows = sqlx::query("SELECT h.*,(SELECT e.recorded_at FROM controller_operation_events e WHERE e.request_id=h.backup_id AND e.kind='backup_prepared') AS backup_at FROM controller_restore_holds h WHERE NOT EXISTS(SELECT 1 FROM controller_restore_releases r WHERE r.restore_id=h.restore_id AND r.project_id=?) ORDER BY h.rowid LIMIT ?")
        .bind(p)
        .bind(MAX_HOLDS + 1)
        .fetch_all(&mut *c)
        .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    if rows.len() as i64 > MAX_HOLDS {
        return Err(OperationError::Integrity);
    }
    let restores = rows
        .iter()
        .map(|r| {
            Ok(HeldRestore {
                restore: r.try_get("restore_id")?,
                backup: r.try_get("backup_id")?,
                manifest: r.try_get("manifest_sha256")?,
                backup_at: r.try_get("backup_at")?,
                restored_at: r.try_get("recorded_at")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let mut checks = Vec::with_capacity(4);
    let (total, open) = sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE s.state='admitted' OR d.state NOT IN ('finished','no_effect')) FROM attempt_states s LEFT JOIN dispatch_operations d USING(project_id,attempt_id) WHERE s.project_id=?")
        .bind(p)
        .fetch_one(&mut *c)
        .await?;
    checks.push(Check {
        name: "work",
        total,
        open,
    });
    // Reads the authenticated launch journal, not only its state columns.
    let mut launches = Check {
        name: "cloud",
        total: 0,
        open: 0,
    };
    let mut after = None;
    loop {
        let page = execution::inspect_journal(c, key, project, after.as_ref(), 50)
            .await
            .map_err(|_| OperationError::Integrity)?;
        for item in &page.items {
            launches.total += 1;
            launches.open += i64::from(!matches!(
                item.execution,
                execution::ReconciledExecution::ConfirmedStopped
                    | execution::ReconciledExecution::ConfirmedNotLaunched
            ));
        }
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    checks.push(launches);
    let (total, open) = sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE finalized=0) FROM liability_revisions l WHERE project_id=?1 AND version=(SELECT max(version) FROM liability_revisions m WHERE m.project_id=?1 AND m.liability_id=l.liability_id)")
        .bind(p)
        .fetch_one(&mut *c)
        .await?;
    checks.push(Check {
        name: "spending",
        total,
        open,
    });
    let (total, open) = github_app::publication::unconfirmed(c, key, project)
        .await
        .map_err(|_| OperationError::Integrity)?;
    checks.push(Check {
        name: "github",
        total,
        open,
    });
    let mut history = [0; 5];
    for (at, query) in [
        "SELECT coalesce(max(sequence),0) FROM financial_events WHERE project_id=?",
        "SELECT coalesce(max(sequence),0) FROM scheduler_events WHERE project_id=?",
        "SELECT coalesce(max(sequence),0) FROM worker_events WHERE project_id=?",
        "SELECT count(*) FROM aws_execution_events WHERE project_id=?",
        "SELECT count(*) FROM git_publication_events WHERE project_id=?",
    ]
    .into_iter()
    .enumerate()
    {
        history[at] = sqlx::query_scalar(query).bind(p).fetch_one(&mut *c).await?;
    }
    Ok(Some(Reconciliation {
        format: 1,
        project: p.to_owned(),
        restores,
        checks,
        history,
        statement: STATEMENT,
    }))
}
/// The proven action that releases the project, in the caller's exact-action transaction.
pub(crate) struct Consent<'a> {
    pub action: &'a str,
    pub actor: &'a str,
    pub at: i64,
}
/// Records the release of every current hold for this project. The caller has just checked
/// that `r` is the reconciliation the Owner proved and that nothing in it is open.
pub(crate) async fn record(
    c: &mut SqliteConnection,
    project: &ProjectId,
    r: &Reconciliation,
    by: Consent<'_>,
) -> Result<(), OperationError> {
    if r.open() {
        return Err(OperationError::Conflict);
    }
    let (text, digest) = (r.text()?, r.digest()?);
    for held in &r.restores {
        one(
            sqlx::query("INSERT INTO controller_restore_releases VALUES(?,?,?,?,?,?,?)")
                .bind(&held.restore)
                .bind(project.as_str())
                .bind(by.action)
                .bind(by.actor)
                .bind(&text)
                .bind(&digest)
                .bind(by.at)
                .execute(&mut *c)
                .await?
                .rows_affected(),
        )?;
    }
    Ok(())
}
