//! Creating a project from an authenticated human session (ADR 0054).
//!
//! Only the installation's first enrolled human may create one, and becomes its
//! Owner in the same transaction. A new project has no plan, budget, connection
//! or worker, so nothing in it can run or spend.
use super::*;

/// The panel lists at most this many projects.
const MAX_PROJECTS: i64 = 100;
/// Recorded as the project's scheduling principal. It is not a human, and a
/// human-bound project refuses plan and budget approval through it.
const SCHEDULER: &str = "controller-scheduler";

#[derive(Debug, PartialEq, Eq)]
pub enum ProjectCreation {
    /// Created now, or by an earlier delivery of this same request.
    Created(String),
    /// This human may not create projects.
    Denied,
    /// The request key was already used for something else.
    Conflict,
    LimitReached,
}

/// One line of visible text, as the browser accepts it.
fn project_name(name: &str) -> Result<&str, AuthError> {
    let name = name.trim();
    if name.is_empty() || name.encode_utf16().count() > 120 || name.chars().any(char::is_control) {
        return Err(AuthError::InvalidInput);
    }
    Ok(name)
}

impl HumanAuth {
    /// Whether `user` is the installation's first enrolled human.
    pub(in crate::controller_keys::human_auth) async fn may_create_projects(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        user: &str,
    ) -> Result<bool, AuthError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM human_enrollment WHERE state='ready' AND user_id=?)",
        )
        .bind(user)
        .fetch_one(&mut **tx)
        .await?)
    }

    /// `key` is 32 lowercase hex digits chosen by the browser. The project id is
    /// derived from it, so a repeated delivery cannot create a second project.
    pub async fn create_human_project(
        &self,
        h: &SessionHandle,
        key: &str,
        name: &str,
        c: &BrowserContext,
    ) -> Result<ProjectCreation, AuthError> {
        let name = project_name(name)?;
        if key.len() != 32
            || !key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(AuthError::InvalidInput);
        }
        let id = format!("prj-{key}");
        let p = ProjectId::new(&id).map_err(|_| AuthError::InvalidInput)?;
        let request = RequestId::new(id.clone()).map_err(|_| AuthError::InvalidInput)?;
        let (mut tx, f, now) = self.browser_transaction(c, Operation::Write).await?;
        let s = self.session_row(&mut tx, h, &f, now, true).await?;
        let user: &str = s.try_get("user_id")?;
        if !self.may_create_projects(&mut tx, user).await? {
            return Ok(ProjectCreation::Denied);
        }
        let taken: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE project_id=?)")
                .bind(&id)
                .fetch_one(&mut *tx)
                .await?;
        if taken {
            let same: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_profiles f JOIN human_project_bindings b USING(project_id) WHERE f.project_id=? AND f.name=? AND b.initial_user=?)")
                .bind(&id)
                .bind(name)
                .bind(user)
                .fetch_one(&mut *tx)
                .await?;
            return Ok(if same {
                ProjectCreation::Created(id)
            } else {
                ProjectCreation::Conflict
            });
        }
        let existing: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
            .fetch_one(&mut *tx)
            .await?;
        if existing >= MAX_PROJECTS {
            return Ok(ProjectCreation::LimitReached);
        }
        one(
            sqlx::query("INSERT INTO projects(project_id,owner_actor) VALUES(?,?)")
                .bind(&id)
                .bind(SCHEDULER)
                .execute(&mut *tx)
                .await?
                .rows_affected(),
        )?;
        self.establish_owner(
            &mut tx,
            &p,
            user,
            SCHEDULER,
            &request,
            "project_created",
            now,
        )
        .await?;
        one(sqlx::query("INSERT INTO project_profiles VALUES(?,?,?)")
            .bind(&id)
            .bind(name)
            .bind(now)
            .execute(&mut *tx)
            .await?
            .rows_affected())?;
        self.session_checkpoint(
            c,
            Operation::Write,
            self.original_deadline(&mut tx, h, &s).await?,
            Checkpoint::BeforeSessionCommit,
            (&f, now),
        )?;
        tx.commit().await?;
        Ok(ProjectCreation::Created(id))
    }
}
