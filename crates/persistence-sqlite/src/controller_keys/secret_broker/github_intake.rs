//! PROD-04 production host intake for one GitHub App's signing key and webhook
//! secret. The controller host supplies both; no browser or worker path reaches it.
//! Storage grants no use: only the Owner's consent to the exact record versions does.
//!
//! Every other provider, connection, record, mode and action stays unavailable, and
//! the Broker's use, entitlement and consumer authorities stay `Unimplemented`.
use super::*;
use crate::controller_keys::github_app::CredentialReference;

/// The host principal recorded in the Broker audit; never a human identity.
pub(in crate::controller_keys) const HOST_OPERATOR: &str = "controller-host-operator";
pub(in crate::controller_keys) const CONNECTION: &str = "github-app";
/// `(record, purpose)` pairs. The purposes are the ones the trusted consumer reads.
pub(in crate::controller_keys) const SIGNING: (&str, &str) = ("signing", "github-app-signing");
pub(in crate::controller_keys) const WEBHOOK: (&str, &str) = ("webhook", "github-webhook");

struct GitHubIntake {
    scope: ConnectionScope,
}
impl HumanAuthority for GitHubIntake {
    fn check(&self, c: &AdminContext<'_>) -> Result<(), BrokerError> {
        let record = match (c.action, c.record) {
            (BrokerAction::CreateConnection, None) => true,
            (BrokerAction::Store | BrokerAction::Replace, Some(r)) => {
                r.connection == self.scope
                    && [SIGNING, WEBHOOK].contains(&(r.record.as_str(), r.purpose.as_str()))
            }
            _ => false,
        };
        if c.request.actor.as_str() != HOST_OPERATOR || *c.scope != self.scope || !record {
            return Err(BrokerError::Forbidden);
        }
        Ok(())
    }
}
/// The one connection an intake for `app` may touch.
pub(in crate::controller_keys) fn scope(
    project: &ProjectId,
    app: i64,
) -> Result<ConnectionScope, BrokerError> {
    Ok(ConnectionScope {
        project: project.clone(),
        connection: ConnectionId::new(CONNECTION)?,
        account: AccountId::new(format!("app-{app}"))?,
        provider: ProviderId::new("github")?,
        mode: ProviderMode::ApiKey,
    })
}
impl SecretBroker {
    pub(in crate::controller_keys) async fn open_github_intake(
        bootstrap: &ControllerBootstrap,
        scope: ConnectionScope,
    ) -> Result<Self, BrokerError> {
        let mut broker = Self::open(bootstrap).await?;
        broker.human = Arc::new(GitHubIntake { scope });
        Ok(broker)
    }
}
/// The current versions of both records of `app`, once the host stored them. Names and
/// versions only; the secrets stay encrypted.
pub(in crate::controller_keys) async fn stored(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    project: &ProjectId,
    app: i64,
) -> Result<Option<[CredentialReference; 2]>, BrokerError> {
    let connection = scope(project, app)?;
    let mut found = Vec::with_capacity(2);
    for (record, purpose) in [SIGNING, WEBHOOK] {
        let version: Option<i64> = sqlx::query_scalar("SELECT r.current_version FROM secret_connections c JOIN secret_records r USING(project_id,connection_id) WHERE c.project_id=? AND c.connection_id=? AND c.account_id=? AND c.provider=? AND c.mode=? AND c.state='active' AND r.record_id=? AND r.purpose=?")
            .bind(project.as_str())
            .bind(connection.connection.as_str())
            .bind(connection.account.as_str())
            .bind(connection.provider.as_str())
            .bind(connection.mode.name())
            .bind(record)
            .bind(purpose)
            .fetch_optional(&mut *c)
            .await?;
        let Some(version) = version else {
            return Ok(None);
        };
        let version = u64::try_from(version).map_err(|_| BrokerError::Integrity)?;
        let record_scope = RecordScope {
            connection: connection.clone(),
            record: RecordId::new(record)?,
            purpose: SecretPurpose::new(purpose)?,
        };
        current_reference_in(c, k, &record_scope, SecretVersion::new(version)?).await?;
        found.push(CredentialReference {
            connection: connection.connection.as_str().into(),
            account: connection.account.as_str().into(),
            record: record.into(),
            version,
        });
    }
    Ok(<[CredentialReference; 2]>::try_from(found).ok())
}
#[cfg(test)]
pub(in crate::controller_keys) async fn stored_fixture(
    c: &mut sqlx::SqliteConnection,
    k: &ControllerKey,
    s: &RecordScope,
    v: u64,
) -> Vec<u8> {
    let envelope = store::load(c, s, SecretVersion::new(v).unwrap())
        .await
        .unwrap();
    crypto::open(k, &envelope).unwrap().0.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intake_authority_admits_only_the_two_github_records_of_its_own_app() {
        let project = ProjectId::new("project-g").unwrap();
        let own = scope(&project, 7).unwrap();
        let authority = GitHubIntake { scope: own.clone() };
        let check = |actor: &str, s: &ConnectionScope, action, record: Option<(&str, &str)>| {
            let record = record.map(|(record, purpose)| RecordScope {
                connection: s.clone(),
                record: RecordId::new(record).unwrap(),
                purpose: SecretPurpose::new(purpose).unwrap(),
            });
            authority.check(&AdminContext {
                request: &AdminRequest {
                    actor: PrincipalId::new(actor).unwrap(),
                    request_id: RequestId::new("request-1").unwrap(),
                },
                scope: s,
                record: record.as_ref(),
                action,
                version: SecretVersion(1),
                commitment: &[0; 32],
            })
        };
        use BrokerAction::*;
        assert!(check(HOST_OPERATOR, &own, CreateConnection, None).is_ok());
        for record in [SIGNING, WEBHOOK] {
            for action in [Store, Replace] {
                assert!(check(HOST_OPERATOR, &own, action, Some(record)).is_ok());
                assert!(check("owner", &own, action, Some(record)).is_err());
            }
            for action in [
                ReadMetadata,
                Revoke,
                Use,
                VerifyIntegrity,
                ExportRecovery,
                CreateConnection,
            ] {
                assert!(check(HOST_OPERATOR, &own, action, Some(record)).is_err());
            }
        }
        for record in [
            (SIGNING.0, WEBHOOK.1),
            (WEBHOOK.0, SIGNING.1),
            ("other", SIGNING.1),
            (SIGNING.0, "model-api"),
        ] {
            assert!(check(HOST_OPERATOR, &own, Store, Some(record)).is_err());
        }
        let mut others = vec![
            scope(&project, 8).unwrap(),
            scope(&ProjectId::new("project-h").unwrap(), 7).unwrap(),
        ];
        let mut provider = own.clone();
        provider.provider = ProviderId::new("aws").unwrap();
        let mut mode = own.clone();
        mode.mode = ProviderMode::CliSubscription;
        others.extend([provider, mode]);
        for other in others {
            assert!(check(HOST_OPERATOR, &other, CreateConnection, None).is_err());
            assert!(check(HOST_OPERATOR, &other, Store, Some(SIGNING)).is_err());
        }
    }
}
