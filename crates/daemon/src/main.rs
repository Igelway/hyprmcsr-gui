use std::process::ExitCode;

use hyprmcsr_core::paths::{Env, Paths};

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let mut profile = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--profile" | "-h" => {
                profile = args.next();
            }
            other if other.starts_with("--profile=") => {
                profile = Some(other.trim_start_matches("--profile=").to_string());
            }
            _ => {}
        }
    }
    let mut env = Env::from_process();
    if let Some(profile) = profile {
        env.profile = Some(profile);
    }
    let paths = match Paths::discover(None, env) {
        Ok(paths) => paths,
        Err(err) => {
            eprintln!("hyprmcsr-daemon: {err}");
            return ExitCode::FAILURE;
        }
    };
    match hyprmcsr_daemon::spawn_blocking_server(paths) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("hyprmcsr-daemon: {err}");
            ExitCode::FAILURE
        }
    }
}
