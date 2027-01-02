//! ADR 0059 production host intake for the API key of one model account. The
//! controller host supplies it; no browser or worker path reaches it. Storage grants
//! no use: that needs the Owner's consent to this version, a check and a permit.
use super::github_intake::HOST_OPERATOR;
use super::*;

/// Record and purpose that the trusted model proxy reads.
pub(in crate::controller_keys) const RECORD: (&str, &str) = ("api-key", "model-api");

struct ModelIntake {
    scope: ConnectionScope,
}
impl HumanAuthority for ModelIntake {
    fn check(&self, c: &AdminContext<'_>) -> Result<(), BrokerError> {
        let record = match (c.action, c.record) {
            (BrokerAction::CreateConnection, None) => true,
            (BrokerAction::Store | BrokerAction::Replace, Some(r)) => {
                r.connection == self.scope && (r.record.as_str(), r.purpose.as_str()) == RECORD
            }
            _ => false,
        };
        if c.request.actor.as_str() != HOST_OPERATOR || *c.scope != self.scope || !record {
            return Err(BrokerError::Forbidden);
        }
        Ok(())
    }
}
/// Each account has its own record, so a new account never replaces an old key.
pub(in crate::controller_keys) fn connection(provider: &str, account: &str) -> String {
    format!("{provider}-{account}")
}
pub(in crate::controller_keys) fn scope(
    project: &ProjectId,
    provider: &str,
    account: &str,
) -> Result<RecordScope, BrokerError> {
    Ok(RecordScope {
        connection: ConnectionScope {
            project: project.clone(),
            connection: ConnectionId::new(connection(provider, account))?,
            account: AccountId::new(account)?,
            provider: ProviderId::new(provider)?,
            mode: ProviderMode::ApiKey,
        },
        record: RecordId::new(RECORD.0)?,
        purpose: SecretPurpose::new(RECORD.1)?,
    })
}
impl SecretBroker {
    pub(in crate::controller_keys) async fn open_model_intake(
        bootstrap: &ControllerBootstrap,
        scope: ConnectionScope,
    ) -> Result<Self, BrokerError> {
        let mut broker = Self::open(bootstrap).await?;
        broker.human = Arc::new(ModelIntake { scope });
        Ok(broker)
    }
}
/// The current version of the key, once the host stored one.
pub(in crate::controller_keys) async fn stored(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    project: &ProjectId,
    provider: &str,
    account: &str,
) -> Result<Option<i64>, BrokerError> {
    let s = scope(project, provider, account)?;
    let version: Option<i64> = sqlx::query_scalar("SELECT r.current_version FROM secret_connections c JOIN secret_records r USING(project_id,connection_id) WHERE c.project_id=? AND c.connection_id=? AND c.account_id=? AND c.provider=? AND c.mode=? AND c.state='active' AND r.record_id=? AND r.purpose=?")
        .bind(project.as_str())
        .bind(s.connection.connection.as_str())
        .bind(account)
        .bind(provider)
        .bind(s.connection.mode.name())
        .bind(RECORD.0)
        .bind(RECORD.1)
        .fetch_optional(&mut *c)
        .await?;
    if let Some(version) = version {
        let version = u64::try_from(version).map_err(|_| BrokerError::Integrity)?;
        current_reference_in(c, k, &s, SecretVersion::new(version)?).await?;
    }
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intake_authority_admits_only_the_key_of_its_own_account() {
        let project = ProjectId::new("project-g").unwrap();
        let own = scope(&project, "anthropic", "main").unwrap();
        let authority = ModelIntake {
            scope: own.connection.clone(),
        };
        let check = |actor: &str, r: &RecordScope, action, with_record: bool| {
            authority.check(&AdminContext {
                request: &AdminRequest {
                    actor: PrincipalId::new(actor).unwrap(),
                    request_id: RequestId::new("request-1").unwrap(),
                },
                scope: &r.connection,
                record: with_record.then_some(r),
                action,
                version: SecretVersion(1),
                commitment: &[0; 32],
            })
        };
        use BrokerAction::*;
        assert!(check(HOST_OPERATOR, &own, CreateConnection, false).is_ok());
        for action in [Store, Replace] {
            assert!(check(HOST_OPERATOR, &own, action, true).is_ok());
            assert!(check("owner", &own, action, true).is_err());
        }
        for action in [ReadMetadata, Revoke, Use, VerifyIntegrity, ExportRecovery] {
            assert!(check(HOST_OPERATOR, &own, action, true).is_err());
        }
        let mut record = own.clone();
        record.record = RecordId::new("signing").unwrap();
        let mut purpose = own.clone();
        purpose.purpose = SecretPurpose::new("github-app-signing").unwrap();
        for other in [
            record,
            purpose,
            scope(&project, "anthropic", "other").unwrap(),
            scope(&project, "openai", "main").unwrap(),
            scope(&ProjectId::new("project-h").unwrap(), "anthropic", "main").unwrap(),
        ] {
            assert!(check(HOST_OPERATOR, &other, Store, true).is_err());
        }
    }
}
