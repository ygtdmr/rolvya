//! RC-04 offline-validation credential intake. Compiled only with the
//! `offline-validation` feature. Production keeps `Unimplemented`, except for the
//! host intake of a GitHub App's two records (`github_intake`, PROD-04).
//!
//! The offline authority admits only host-operator connection creation and
//! first storage for `offline-` scopes in API-key mode, plus the simulator's one
//! AWS controller record (account `000000000000`, which AWS cannot assign) and
//! the GitHub simulator's App signing key and webhook secret. Everything else (reads,
//! replacement, revocation, recovery export) stays unavailable. The secret value
//! is still encrypted and audited by the production Broker code.
use super::*;
use crate::BeginImmediate as _;
use crate::controller_keys::{
    github_app::offline as github, worker_auth::aws_fargate::offline as aws,
};

/// The only principal the offline intake accepts; never a human identity.
pub const OFFLINE_OPERATOR: &str = "offline-host-operator";

struct OfflineIntake;
impl HumanAuthority for OfflineIntake {
    fn check(&self, c: &AdminContext<'_>) -> Result<(), BrokerError> {
        let scope = c.scope;
        let offline = [
            scope.connection.as_str(),
            scope.account.as_str(),
            scope.provider.as_str(),
        ]
        .into_iter()
        .all(|s| s.starts_with("offline-"));
        // Production code fixes the `aws` provider name, a 12-digit account and
        // the purpose, so this scope cannot carry the prefix.
        let simulated_aws = scope.provider.as_str() == "aws"
            && scope.account.as_str() == aws::ACCOUNT
            && scope.connection.as_str() == aws::CONNECTION;
        // Production code also fixes the `github` provider name and purposes.
        let simulated_github = scope.provider.as_str() == "github"
            && scope.account.as_str() == github::ACCOUNT
            && scope.connection.as_str() == github::CONNECTION;
        let record = match (c.action, c.record) {
            (BrokerAction::CreateConnection, None) => true,
            (BrokerAction::Store, Some(r)) => {
                r.connection == *scope
                    && if simulated_aws {
                        r.record.as_str() == aws::RECORD && r.purpose.as_str() == aws::PURPOSE
                    } else if simulated_github {
                        matches!(
                            (r.record.as_str(), r.purpose.as_str()),
                            (github::SIGNING_RECORD, "github-app-signing")
                                | (github::WEBHOOK_RECORD, "github-webhook")
                        )
                    } else {
                        r.record.as_str().starts_with("offline-")
                            && r.purpose.as_str() == "offline-model"
                    }
            }
            _ => false,
        };
        if c.request.actor.as_str() != OFFLINE_OPERATOR
            || !(offline || simulated_aws || simulated_github)
            || scope.mode != ProviderMode::ApiKey
            || !record
        {
            return Err(BrokerError::Forbidden);
        }
        Ok(())
    }
}

impl SecretBroker {
    /// Production Broker storage, encryption and audit with offline intake only.
    pub async fn open_offline(bootstrap: &ControllerBootstrap) -> Result<Self, BrokerError> {
        let mut broker = Self::open(bootstrap).await?;
        broker.human = Arc::new(OfflineIntake);
        Ok(broker)
    }
    /// One audited planner use of the verified offline model credential. The
    /// transport that receives it has no getter and reaches only the simulator.
    pub(crate) async fn consume_planner(
        &self,
        registry: &crate::controller_keys::provider_accounts::ProviderRegistry,
        project: &ProjectId,
    ) -> Result<crate::offline::ModelTransport, BrokerError> {
        let mut tx = self.store.pool.begin_immediate().await?;
        let (scope, version) = self.planner_reference(registry, &mut tx, project).await?;
        let envelope = store::load(&mut tx, &scope, version).await?;
        let value = crypto::open(&self.key, &envelope)?;
        let text = std::str::from_utf8(&value.0).map_err(|_| BrokerError::InvalidInput)?;
        let transport = crate::offline::ModelTransport::new(Zeroizing::new(text.to_owned()))
            .ok_or(BrokerError::InvalidInput)?;
        drop(value);
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| BrokerError::Randomness)?;
        let id: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let request = AdminRequest {
            actor: PrincipalId::new("offline-main-planner")
                .map_err(|_| BrokerError::InvalidInput)?,
            request_id: RequestId::new(format!("planner-{id}"))
                .map_err(|_| BrokerError::InvalidInput)?,
        };
        self.audit(
            &mut tx,
            &request,
            &scope.connection,
            Some(&scope),
            BrokerAction::Use,
            "accepted",
        )
        .await?;
        tx.commit().await?;
        Ok(transport)
    }
    /// The same checks again after the call: a model answer produced under an
    /// authority that has since been withdrawn is discarded.
    pub(crate) async fn planner_current(
        &self,
        registry: &crate::controller_keys::provider_accounts::ProviderRegistry,
        project: &ProjectId,
    ) -> Result<(), BrokerError> {
        let mut tx = self.store.pool.begin().await?;
        self.planner_reference(registry, &mut tx, project).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn planner_reference(
        &self,
        registry: &crate::controller_keys::provider_accounts::ProviderRegistry,
        c: &mut sqlx::SqliteConnection,
        project: &ProjectId,
    ) -> Result<(RecordScope, SecretVersion), BrokerError> {
        if !crate::controller_keys::operations::external_authority_available(c, project).await? {
            return Err(BrokerError::UnavailableAuthority);
        }
        let now = self.now()?;
        let (scope, version) = registry
            .planner_reference(
                c,
                project,
                crate::offline::CONNECTION,
                crate::offline::MODEL,
                now,
            )
            .await
            .map_err(|_| BrokerError::Forbidden)?;
        if scope.purpose.as_str() != "offline-model" {
            return Err(BrokerError::Forbidden);
        }
        current_reference_in(c, &self.key, &scope, version).await?;
        Ok((scope, version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope(prefix: &str) -> ConnectionScope {
        ConnectionScope {
            project: ProjectId::new("project-o").unwrap(),
            connection: ConnectionId::new(format!("{prefix}connection")).unwrap(),
            account: AccountId::new(format!("{prefix}account")).unwrap(),
            provider: ProviderId::new(format!("{prefix}provider")).unwrap(),
            mode: ProviderMode::ApiKey,
        }
    }
    fn check(
        actor: &str,
        scope: &ConnectionScope,
        action: BrokerAction,
        record: Option<&RecordScope>,
    ) -> Result<(), BrokerError> {
        let request = AdminRequest {
            actor: PrincipalId::new(actor).unwrap(),
            request_id: RequestId::new("request-1").unwrap(),
        };
        OfflineIntake.check(&AdminContext {
            request: &request,
            scope,
            record,
            action,
            version: SecretVersion(1),
            commitment: &[0; 32],
        })
    }
    #[test]
    fn offline_intake_accepts_only_operator_creation_and_first_store_of_offline_scopes() {
        let s = scope("offline-");
        let record = RecordScope {
            connection: s.clone(),
            record: RecordId::new("offline-credential").unwrap(),
            purpose: SecretPurpose::new("offline-model").unwrap(),
        };
        assert!(check(OFFLINE_OPERATOR, &s, BrokerAction::CreateConnection, None).is_ok());
        assert!(check(OFFLINE_OPERATOR, &s, BrokerAction::Store, Some(&record)).is_ok());
        // Any other actor, scope, mode, purpose or action is refused.
        assert!(check("owner", &s, BrokerAction::CreateConnection, None).is_err());
        let real = scope("real-");
        assert!(
            check(
                OFFLINE_OPERATOR,
                &real,
                BrokerAction::CreateConnection,
                None
            )
            .is_err()
        );
        let mut cli = s.clone();
        cli.mode = ProviderMode::CliSubscription;
        assert!(check(OFFLINE_OPERATOR, &cli, BrokerAction::CreateConnection, None).is_err());
        let mut purpose = record.clone();
        purpose.purpose = SecretPurpose::new("model-api").unwrap();
        assert!(check(OFFLINE_OPERATOR, &s, BrokerAction::Store, Some(&purpose)).is_err());
        // The simulator's AWS record, and nothing that merely resembles it.
        let aws_scope = |provider: &str, account: &str, connection: &str| ConnectionScope {
            project: ProjectId::new("project-o").unwrap(),
            connection: ConnectionId::new(connection).unwrap(),
            account: AccountId::new(account).unwrap(),
            provider: ProviderId::new(provider).unwrap(),
            mode: ProviderMode::ApiKey,
        };
        let store = |s: &ConnectionScope, record: &str, purpose: &str| {
            let record = RecordScope {
                connection: s.clone(),
                record: RecordId::new(record).unwrap(),
                purpose: SecretPurpose::new(purpose).unwrap(),
            };
            check(OFFLINE_OPERATOR, s, BrokerAction::Store, Some(&record))
        };
        let simulated = aws_scope("aws", aws::ACCOUNT, aws::CONNECTION);
        assert!(store(&simulated, aws::RECORD, aws::PURPOSE).is_ok());
        assert!(store(&simulated, aws::RECORD, "offline-model").is_err());
        assert!(store(&simulated, "offline-other", aws::PURPOSE).is_err());
        assert!(store(&s, aws::RECORD, aws::PURPOSE).is_err());
        for other in [
            aws_scope("aws", "123456789012", aws::CONNECTION),
            aws_scope("aws", aws::ACCOUNT, "aws-controller"),
            aws_scope("offline-aws", aws::ACCOUNT, aws::CONNECTION),
        ] {
            assert!(
                check(
                    OFFLINE_OPERATOR,
                    &other,
                    BrokerAction::CreateConnection,
                    None
                )
                .is_err()
            );
            assert!(store(&other, aws::RECORD, aws::PURPOSE).is_err());
        }
        let github = aws_scope("github", github::ACCOUNT, github::CONNECTION);
        assert!(store(&github, github::SIGNING_RECORD, "github-app-signing").is_ok());
        assert!(store(&github, github::WEBHOOK_RECORD, "github-webhook").is_ok());
        assert!(store(&github, github::WEBHOOK_RECORD, "github-app-signing").is_err());
        assert!(store(&github, github::SIGNING_RECORD, "github-webhook").is_err());
        assert!(store(&github, "offline-other", "github-app-signing").is_err());
        let real = aws_scope("github", "installation-7", github::CONNECTION);
        assert!(
            check(
                OFFLINE_OPERATOR,
                &real,
                BrokerAction::CreateConnection,
                None
            )
            .is_err()
        );
        assert!(store(&real, github::SIGNING_RECORD, "github-app-signing").is_err());
        for action in [
            BrokerAction::ReadMetadata,
            BrokerAction::Replace,
            BrokerAction::Revoke,
            BrokerAction::Use,
            BrokerAction::VerifyIntegrity,
            BrokerAction::ExportRecovery,
        ] {
            assert!(check(OFFLINE_OPERATOR, &s, action, Some(&record)).is_err());
        }
    }
}
