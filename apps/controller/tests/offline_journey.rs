//! RC-04/RC-05: the installed offline binary as built for tests, through the same
//! journey the release tool runs on the optimized binary. It also runs in a
//! container without network (`scripts/offline-container-journey.sh`).
#[path = "../../release/src/journey.rs"]
mod journey;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installed_offline_binary_runs_from_empty_disk_to_simulated_pull_requests() {
    let report = journey::run(&journey::Inputs {
        binary: std::path::Path::new(env!("CARGO_BIN_EXE_rolvya-controller-offline")),
        web: None,
        app_key: std::env::var_os("ROLVYA_OFFLINE_APP_KEY").map(Into::into),
        require_no_network: std::env::var_os("ROLVYA_REQUIRE_NO_NETWORK").is_some(),
    })
    .await
    .unwrap_or_else(|f| panic!("{}: {}", f.stage, f.detail));
    assert!(report.service_peak_rss_kib > 0);
    // The drill restores the backup it has just taken.
    assert!(report.drill.recovery_time_millis > 0);
    assert!(report.drill.recovery_point_seconds < 600);
    assert_eq!(
        report.stages.iter().map(|s| s.0).collect::<Vec<_>>(),
        journey::STAGES
    );
}
