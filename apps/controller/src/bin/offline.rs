//! RC-04 offline-validation controller. Never packaged for production: it is
//! built only with the `offline-validation` feature and accepts only an
//! offline-validation configuration (loopback, no mail/support endpoints).
#[path = "../cli.rs"]
mod cli;

#[tokio::main]
async fn main() {
    if let Err(error) = cli::run(cli::Profile::OfflineValidation).await {
        eprintln!("{error}");
        std::process::exit(1)
    }
}
