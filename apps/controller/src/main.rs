//! Packaged production controller. Composes only closed execution authority.
mod cli;

#[tokio::main]
async fn main() {
    if let Err(error) = cli::run(cli::Profile::Production).await {
        eprintln!("{error}");
        std::process::exit(1)
    }
}
