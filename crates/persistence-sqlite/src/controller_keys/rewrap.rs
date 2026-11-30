//! RC-08: every record whose data key is wrapped by the controller KEK.
//! No plaintext leaves this boundary. Content, its nonce and its AAD never change.
use super::{
    ControllerKey, human_auth::sessions::factors, secret_broker, worker_auth::aws_fargate,
};
use sqlx::SqliteConnection;

pub(super) const PAGE: i64 = 256;
/// A single transaction stays bounded; the Broker registry is far smaller.
const MAX_RECORDS: u64 = 65536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RewrapError;
impl From<sqlx::Error> for RewrapError {
    fn from(_: sqlx::Error) -> Self {
        Self
    }
}

/// Opens every wrapped record under `current`. With `next`, also moves each data key
/// to the KEK of `next` in the caller's transaction. Any failure must roll it back.
pub(super) async fn all(
    c: &mut SqliteConnection,
    current: &ControllerKey,
    next: Option<&ControllerKey>,
) -> Result<u64, RewrapError> {
    let records: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM secret_versions)+(SELECT count(*) FROM human_factors)+(SELECT count(*) FROM aws_protected_challenges)+(SELECT count(*) FROM aws_verifier_bootstrap)")
        .fetch_one(&mut *c)
        .await?;
    let records = u64::try_from(records).map_err(|_| RewrapError)?;
    if records > MAX_RECORDS {
        return Err(RewrapError);
    }
    let mut done = secret_broker::rewrap_records(c, current, next).await?;
    checkpoint("rotation-broker");
    done += factors::rewrap_records(c, current, next).await?;
    checkpoint("rotation-factors");
    done += aws_fargate::rewrap_challenges(c, current, next).await?;
    checkpoint("rotation-challenges");
    done += aws_fargate::rewrap_verifiers(c, current, next).await?;
    checkpoint("rotation-verifiers");
    if done != records {
        return Err(RewrapError);
    }
    if let Some(next) = next {
        let version = next.wrapping().key_version as i64;
        let stale: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM secret_versions WHERE wrap_key_version<>?1)+(SELECT count(*) FROM human_factors WHERE key_version<>?1)+(SELECT count(*) FROM aws_protected_challenges WHERE key_version<>?1)+(SELECT count(*) FROM aws_verifier_bootstrap WHERE wrap_key_version<>?1)")
            .bind(version)
            .fetch_one(&mut *c)
            .await?;
        if stale != 0 {
            return Err(RewrapError);
        }
    }
    Ok(done)
}
#[cfg(test)]
fn checkpoint(stage: &str) {
    super::operations::tests::checkpoint(stage)
}
#[cfg(not(test))]
fn checkpoint(_: &str) {}
