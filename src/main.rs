use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    wx_lite::cli::run().await
}
