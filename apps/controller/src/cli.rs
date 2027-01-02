//! Shared host command line for the production and offline-validation binaries.
use rolvya_persistence_sqlite::controller_keys::{
    human_auth::{HumanId, Password},
    operations::*,
};
use std::{
    io::{IsTerminal, Read},
    path::Path,
};
use zeroize::Zeroizing;

fn input(limit: usize) -> Result<Zeroizing<Vec<u8>>, OperationError> {
    if std::io::stdin().is_terminal() {
        return Err(OperationError::Unauthorized);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    std::io::stdin()
        .lock()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| OperationError::Storage)?;
    if bytes.len() > limit {
        return Err(OperationError::ResourceLimit);
    }
    Ok(bytes)
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupInput {
    request: String,
    sha256: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HumanInput {
    spec: EnrollmentSpec,
    password: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingInput {
    project: String,
    human: String,
    legacy: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectInput {
    project: String,
}
#[cfg(feature = "offline-validation")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct IntakeInput {
    project: String,
    request: String,
    secret: String,
}
#[cfg(feature = "offline-validation")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectIntakeInput {
    project: String,
    ceiling_minor: i64,
}
#[cfg(feature = "offline-validation")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AwsIntakeInput {
    project: String,
    request: String,
}
#[cfg(feature = "offline-validation")]
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GitIntakeInput {
    project: String,
    request: String,
    pkcs8: String,
}
const INSPECTED_STATUS: &str = r#"{"level":"configuration_inspected","execution_allowed":false}"#;
/// Which composition this executable is. The packaged production binary is
/// built without the `offline-validation` feature; even when a test build has
/// it, the production entry point refuses an offline configuration and the
/// offline entry point refuses a production one.
#[derive(Clone, Copy, PartialEq, Eq)]
// Each binary constructs exactly one variant; the module is shared by both.
#[allow(dead_code)]
pub(crate) enum Profile {
    Production,
    OfflineValidation,
}
pub(crate) async fn run(profile: Profile) -> Result<(), OperationError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args
        .first()
        .map(String::as_str)
        .ok_or(OperationError::InvalidConfiguration)?;
    if args.len() == 2 && command == "asset-digest" {
        println!("{}", asset_digest(Path::new(&args[1]))?);
        return Ok(());
    }
    if args.len() == 2 && command == "generate-secret" {
        HostOperator::generate_protection_secret(Path::new(&args[1]))?;
        println!("protection secret published to restricted file");
        return Ok(());
    }
    if args.len() == 3 && command == "generate-activity-key" {
        println!(
            "{}",
            HostOperator::generate_activity_key(Path::new(&args[1]), Path::new(&args[2]))?
        );
        return Ok(());
    }
    // RC-04: the separate verifier process. It takes no configuration path.
    #[cfg(feature = "offline-validation")]
    if args.len() == 1 && command == "offline-verify" && profile == Profile::OfflineValidation {
        return rolvya_persistence_sqlite::offline::verifier_process(&input(65536)?)
            .await
            .map_err(|_| OperationError::Unauthorized);
    }
    // The verifier process starts each verification command through this program.
    #[cfg(feature = "offline-validation")]
    if profile == Profile::OfflineValidation {
        let raw: Vec<_> = std::env::args_os().skip(1).collect();
        if let Some(code) = rolvya_persistence_sqlite::offline::verifier_command(&raw) {
            std::process::exit(i32::from(code != std::process::ExitCode::SUCCESS));
        }
    }
    if !(2..=4).contains(&args.len()) {
        return Err(OperationError::InvalidConfiguration);
    }
    let config = DeploymentConfig::load(Path::new(&args[1]))?;
    if config.is_offline_validation() != (profile == Profile::OfflineValidation) {
        return Err(OperationError::InvalidConfiguration);
    }
    if command == "migrate" && args.len() == 2 {
        HostOperator::migrate(&config).await?;
        println!("reviewed schema migration verified; execution remains disabled");
        return Ok(());
    }
    if command == "serve" && args.len() == 2 {
        let service = match profile {
            Profile::Production => ControllerService::prepare(config).await?,
            #[cfg(feature = "offline-validation")]
            Profile::OfflineValidation => {
                println!(
                    "{{\"event\":\"offline_validation_profile\",\"billable_execution_allowed\":false}}"
                );
                ControllerService::prepare_offline(config).await?
            }
            #[cfg(not(feature = "offline-validation"))]
            Profile::OfflineValidation => return Err(OperationError::InvalidConfiguration),
        };
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .map_err(|_| OperationError::Unavailable)?;
        return service
            .serve(async move {
                tokio::select! {_ = term.recv()=>{},_ = tokio::signal::ctrl_c()=>{}}
            })
            .await;
    }
    if command == "restore-db" && args.len() == 4 {
        let source = FilesystemDestination::open(Path::new(&args[2]))?;
        let r = HostOperator::restore_database(&config, &source, &args[3]).await?;
        println!(
            "{}",
            serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
        );
        return Ok(());
    }
    // PROD-01 host checks. Neither opens the database or changes controller state.
    if command == "check-tls" && args.len() == 2 {
        let r = HostOperator::check_tls(&config)?;
        println!(
            "{}",
            serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
        );
        return Ok(());
    }
    if command == "qualify-storage" && args.len() == 2 {
        let r = HostOperator::qualify_storage(&config).await?;
        println!(
            "{}",
            serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
        );
        // The report is printed either way; a failed probe still exits unsuccessfully.
        return if r.qualified {
            Ok(())
        } else {
            Err(OperationError::UnsafeFilesystem)
        };
    }
    // ADR 0055: usable on a new host, before any controller database exists.
    if command == "offsite-list" && args.len() == 2 {
        println!(
            "{}",
            serde_json::to_string(&HostOperator::list_offsite(&config).await?)
                .map_err(|_| OperationError::Integrity)?
        );
        return Ok(());
    }
    if command == "offsite-fetch" && args.len() == 4 {
        let point = HostOperator::fetch_offsite(&config, &args[2], Path::new(&args[3])).await?;
        println!(
            "{}",
            serde_json::to_string(&point).map_err(|_| OperationError::Integrity)?
        );
        return Ok(());
    }
    let op = HostOperator::open(config).await?;
    let result = match (command, args.len()) {
        ("inspect", 2) => {
            println!("{}", op.state().await?);
            Ok(())
        }
        ("prepare-setup", 2) => {
            let r = op.prepare_setup().await?;
            println!(
                "{}",
                serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("initialize", 2) => {
            let body = input(4096)?;
            let v: SetupInput =
                serde_json::from_slice(&body).map_err(|_| OperationError::InvalidConfiguration)?;
            op.initialize(&v.request, &v.sha256).await
        }
        ("prepare-human", 2) => {
            let bytes = input(8192)?;
            let body: HumanInput =
                serde_json::from_slice(&bytes).map_err(|_| OperationError::InvalidConfiguration)?;
            let password = Password::new(body.password.into_bytes())
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let r = op.prepare_enrollment(&body.spec, Some(&password)).await?;
            println!(
                "{}",
                serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("enroll-human", 3) => {
            let proof = SignedEnrollment::load(Path::new(&args[2]))?;
            let password = Password::new(input(1024)?.to_vec())
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let human = op.enroll(&proof, Some(&password)).await?;
            println!("enrolled human {}", human.as_str());
            Ok(())
        }
        ("prepare-binding", 2) => {
            let bytes = input(4096)?;
            let body: BindingInput =
                serde_json::from_slice(&bytes).map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let human =
                HumanId::parse(body.human).map_err(|_| OperationError::InvalidConfiguration)?;
            let r = op.prepare_binding(&project, &human, &body.legacy).await?;
            println!(
                "{}",
                serde_json::to_string(&r).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("inspect-qualification", 2) => {
            let body: QualificationInspection = serde_json::from_slice(&input(131072)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.inspect_qualification(&body).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("inspect-account-qualification", 2) => {
            let body: AccountInspection = serde_json::from_slice(&input(16384)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            op.inspect_account_qualification(&body).await?;
            println!("{INSPECTED_STATUS}");
            Ok(())
        }
        ("qualification-report", 2) => {
            let body:rolvya_persistence_sqlite::controller_keys::qualification::QualificationScope=serde_json::from_slice(&input(8192)?).map_err(|_|OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.qualification_report(&body).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("verify-qualification", 2) => {
            let body: rolvya_persistence_sqlite::controller_keys::qualification::SignedEvidence =
                serde_json::from_slice(&input(16384)?)
                    .map_err(|_| OperationError::InvalidConfiguration)?;
            op.verify_qualification(&body).await?;
            println!("qualification evidence committed; execution remains separately gated");
            Ok(())
        }
        ("revoke-qualification", 2) => {
            let body: QualificationRevocation = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            op.revoke_qualification(&body).await?;
            println!("qualification revoked; financial holds preserved");
            Ok(())
        }
        ("estimate-exposure", 2) => {
            let body: ExposureInspection = serde_json::from_slice(&input(65536)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.estimate_exposure(&body)?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("inspect-provider-operations", 2) => {
            let query:rolvya_persistence_sqlite::controller_keys::worker_auth::aws_fargate::execution::ReconciliationQuery=serde_json::from_slice(&input(4096)?).map_err(|_|OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.inspect_provider_operations(&query).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // RC-04: an offline project and its simulated first ceiling (USD cents).
        // The packaged production controller has no such command.
        #[cfg(feature = "offline-validation")]
        ("offline-project-intake", 2) if profile == Profile::OfflineValidation => {
            let body: ProjectIntakeInput = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            op.offline_project_intake(&project, body.ceiling_minor)
                .await?;
            println!("offline project recorded; ceiling is simulated");
            Ok(())
        }
        // RC-04: host credential intake for the offline profile only.
        #[cfg(feature = "offline-validation")]
        ("offline-provider-intake", 2) if profile == Profile::OfflineValidation => {
            let body: IntakeInput = serde_json::from_slice(&input(8192)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let request = rolvya_persistence_sqlite::RequestId::new(body.request)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let secret = rolvya_persistence_sqlite::secret_broker::SecretValue::new(
                Zeroizing::new(body.secret).as_bytes().to_vec(),
            )
            .map_err(|_| OperationError::InvalidConfiguration)?;
            let draft = op
                .offline_provider_intake(&project, &request, secret)
                .await?;
            println!(
                "{}",
                serde_json::to_string(&draft).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // RC-09: the offline mail receiver's signed delivery statement (stdin JSON).
        #[cfg(feature = "offline-validation")]
        ("offline-record-mail-delivery", 2) if profile == Profile::OfflineValidation => {
            let body: rolvya_persistence_sqlite::controller_keys::human_auth::operational_mail::SignedDelivery =
                serde_json::from_slice(&input(8192)?)
                    .map_err(|_| OperationError::InvalidConfiguration)?;
            op.offline_record_mail_delivery(&body).await?;
            println!("offline mail delivery recorded");
            Ok(())
        }
        // RC-04: simulated AWS account enrollment drafts, offline profile only.
        #[cfg(feature = "offline-validation")]
        ("offline-aws-intake", 2) if profile == Profile::OfflineValidation => {
            let body: AwsIntakeInput = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let request = rolvya_persistence_sqlite::RequestId::new(body.request)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let drafts = op.offline_aws_intake(&project, &request).await?;
            println!(
                "{}",
                serde_json::to_string(&drafts).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // RC-04: simulated GitHub App key intake, offline profile only. The key
        // is base64 PKCS#8 DER on stdin. Never supply a real App key.
        #[cfg(feature = "offline-validation")]
        ("offline-git-intake", 2) if profile == Profile::OfflineValidation => {
            let body: GitIntakeInput = serde_json::from_slice(&input(16384)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let request = rolvya_persistence_sqlite::RequestId::new(body.request)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let binding = op
                .offline_git_intake(&project, &request, Zeroizing::new(body.pkcs8))
                .await?;
            println!(
                "{}",
                serde_json::to_string(&binding).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // PROD-04: stores the App key and webhook secret. It activates no GitHub access.
        ("github-app-intake", 2) if profile == Profile::Production => {
            let body: GitHubAppIntake = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.github_app_intake(&body).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // ADR 0059: stores the API key of the configured model account. It permits no call.
        ("model-key-intake", 2) if profile == Profile::Production => {
            let body: ModelKeyIntake = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.model_key_intake(&body).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // PROD-04: one read-only GitHub check; needs the `github` configuration section.
        ("github-inspect", 2) if profile == Profile::Production => {
            let body: ProjectInput = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            let project = rolvya_domain::ids::ProjectId::new(&body.project)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.github_inspect(&project).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("readiness", 2) => {
            println!(
                "{}",
                serde_json::to_string(&op.readiness().await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("backup", 3) => {
            let class = match args[2].as_str() {
                "frequent" => BackupClass::Frequent,
                "daily" => BackupClass::Daily,
                _ => return Err(OperationError::InvalidConfiguration),
            };
            println!(
                "{}",
                serde_json::to_string(&op.backup(class).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        // RC-06: copies and signs new activity. The seed path is outside every
        // configured directory and is read by this command only.
        ("archive-activity", 3) => {
            println!(
                "{{\"checkpoints\":{}}}",
                op.archive_activity(Path::new(&args[2])).await?
            );
            Ok(())
        }
        ("verify-activity", 2) => {
            let report = op.verify_activity().await?;
            println!(
                "{}",
                serde_json::to_string(&report).map_err(|_| OperationError::Integrity)?
            );
            if report.verified {
                Ok(())
            } else {
                Err(OperationError::Integrity)
            }
        }
        // RC-07: continues Owner-approved copies of archive history. Exits non-zero
        // while any migration is blocked, so that a scheduler reports it.
        ("migrate-activity", 2) => {
            let report = op.migrate_activity().await?;
            println!(
                "{}",
                serde_json::to_string(&report).map_err(|_| OperationError::Integrity)?
            );
            if report.iter().any(|m| m.state == "blocked") {
                Err(OperationError::Integrity)
            } else {
                Ok(())
            }
        }
        // ADR 0055: what `serve` does every minute, for the first check of a new bucket.
        ("offsite-copy", 2) => {
            println!(
                "{}",
                serde_json::to_string(&op.copy_offsite().await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("retention", 2) => {
            println!("{}", op.retain_backups().await?);
            Ok(())
        }
        // RC-08: approved steps of a key rotation. Stop the service first.
        ("prepare-key-rotation", 3) => {
            let step = match args[2].as_str() {
                "stage" => RotationStep::Stage,
                "activate" => RotationStep::Activate,
                "abandon" => RotationStep::Abandon,
                _ => return Err(OperationError::InvalidConfiguration),
            };
            println!(
                "{}",
                serde_json::to_string(&op.prepare_key_rotation(step).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("rotate-key", 2) => {
            let v: SetupInput = serde_json::from_slice(&input(4096)?)
                .map_err(|_| OperationError::InvalidConfiguration)?;
            println!(
                "{}",
                serde_json::to_string(&op.rotate_key(&v.request, &v.sha256).await?)
                    .map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        ("export-kit", 3) => {
            op.export_recovery_kit(Path::new(&args[2]), &input(32)?)
                .await
        }
        ("recover-key", 3) => {
            let receipt = op
                .recover_controller_key(Path::new(&args[2]), &input(32)?)
                .await?;
            println!(
                "{}",
                serde_json::to_string(&receipt).map_err(|_| OperationError::Integrity)?
            );
            Ok(())
        }
        _ => Err(OperationError::InvalidConfiguration),
    };
    op.close().await;
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn account_inspection_diagnostics_expose_only_static_validation_status() {
        let value: serde_json::Value = serde_json::from_str(super::INSPECTED_STATUS).unwrap();
        let fields = value.as_object().unwrap();
        assert_eq!(
            fields.len(),
            2,
            "Account inspection must not export account-derived fingerprints or credential metadata"
        );
        assert_eq!(fields["level"], "configuration_inspected");
        assert_eq!(fields["execution_allowed"], false);
    }
}
