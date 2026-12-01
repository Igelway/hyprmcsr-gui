use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::{CommandFactory, Parser, Subcommand};
use serde_json::{json, Value};

use hyprmcsr_core::client;
use hyprmcsr_core::config::{self, Profile};
use hyprmcsr_core::hyprland::Hyprland;
use hyprmcsr_core::observer::{spawn_observer, Engine};
use hyprmcsr_core::paths::{self, Env, Paths};
use hyprmcsr_core::prism::{self, PrismContext};
use hyprmcsr_core::state::StateStore;
use hyprmcsr_core::{audio, deps, jars, session, version, worlds, Error, Result};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn stop_handler(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}

#[derive(Parser)]
#[command(
    name = "hyprmcsr",
    version,
    about = "Minecraft speedrunning automation for Hyprland",
    disable_help_subcommand = false
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Initialize hyprmcsr and create a profile
    Setup {
        #[arg(long)]
        base_profile: Option<String>,
        #[arg(long)]
        force: bool,
    },
    /// Check required and optional dependencies
    CheckDependencies,
    /// Start a profile session
    Run,
    /// End the current session
    Destroy,
    /// Delete old Minecraft worlds
    DeleteOldWorlds { regex: String, keep: u32 },
    /// Download and run a JAR from repositories.json
    RunJar {
        name: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Enable or disable PipeWire audio splitting
    SetupAudioSplitter {
        action: Option<String>,
        device: Option<String>,
        #[arg(long)]
        restart: bool,
        #[arg(long)]
        no_restart: bool,
    },
    /// Update hyprmcsr (packaging hook)
    Update,
    /// Show version information
    Version {
        #[arg(long)]
        json: bool,
    },
    /// Session/observer/mode status
    Status {
        #[arg(long)]
        json: bool,
    },
    /// List profiles
    Profiles {
        #[arg(long)]
        json: bool,
    },
    /// List PrismLauncher or MCSR Launcher instances
    Instances {
        #[arg(long)]
        json: bool,
    },
    /// Dependency report
    Deps {
        #[arg(long)]
        json: bool,
    },
    /// Read or validate configuration
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Manage the per-profile daemon
    Daemon {
        #[command(subcommand)]
        cmd: DaemonCmd,
    },
    /// Start or stop a session through the daemon
    Session {
        #[command(subcommand)]
        cmd: SessionCmd,
    },
    /// Manage binds
    Binds {
        #[command(subcommand)]
        cmd: BindsCmd,
    },
    /// Get or set the current mode
    Mode {
        #[command(subcommand)]
        cmd: ModeCmd,
    },
    /// Read state or watch events
    State {
        #[command(subcommand)]
        cmd: StateCmd,
    },
    /// Run the state observer without a daemon (internal/headless)
    Observe {
        #[arg(long)]
        json: bool,
    },
    /// Internal: user mode switch (called by Hyprland binds)
    #[command(alias = "toggle_mode")]
    ToggleMode {
        mode: String,
        #[arg(long)]
        force: bool,
    },
    /// Internal: toggle binds (called by Hyprland binds)
    ToggleBinds { value: Option<String> },
    /// Internal: run a custom bind
    CustomBind { key: String },
    /// PrismLauncher wrapper (internal)
    #[command(hide = true)]
    InstanceWrapper {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Wrapper monitor helper (internal)
    #[command(name = "__wrapper-monitor", hide = true)]
    WrapperMonitor,
    /// Daemon server (internal)
    #[command(name = "__daemon", hide = true)]
    DaemonServe,
}

#[derive(Subcommand)]
enum ConfigCmd {
    Validate {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Get {
        path: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    Set {
        path: String,
        value: String,
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum DaemonCmd {
    Start,
    Stop,
    /// Run the daemon server in the foreground
    Run,
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SessionCmd {
    Start {
        #[arg(long)]
        no_tools: bool,
        #[arg(long)]
        close_prism: bool,
        #[arg(long)]
        json: bool,
    },
    Stop {
        #[arg(long)]
        json: bool,
    },
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum BindsCmd {
    List {
        #[arg(long)]
        json: bool,
    },
    Set {
        kind: String,
        key: String,
        value: Option<String>,
    },
    Remove {
        kind: String,
        key: Option<String>,
    },
}

#[derive(Subcommand)]
enum ModeCmd {
    Get {
        #[arg(long)]
        json: bool,
    },
    Set {
        mode: String,
        #[arg(long)]
        force: bool,
    },
    Apply {
        mode: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum StateCmd {
    Get {
        #[arg(long)]
        json: bool,
    },
    Watch {
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let args = normalize_args(std::env::args_os().collect());
    if args
        .iter()
        .skip(1)
        .any(|arg| arg.to_string_lossy() == "--version")
    {
        return match cmd_version(false) {
            Ok(code) => ExitCode::from(code as u8),
            Err(err) => {
                eprintln!("hyprmcsr: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let cli = Cli::parse_from(args);
    let Some(command) = cli.command else {
        let _ = Cli::command().print_help();
        return ExitCode::from(1);
    };
    match dispatch(command) {
        Ok(code) => ExitCode::from(code as u8),
        Err(err) => {
            eprintln!("hyprmcsr: {err}");
            ExitCode::from(1)
        }
    }
}

/// `-h/--profile` and `-p PROFILE` are consumed before clap because the
/// reference uses `-h` for the hyprmcsr profile, not help.
fn normalize_args(args: Vec<OsString>) -> Vec<OsString> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.into_iter();
    let Some(program) = iter.next() else {
        return Vec::new();
    };
    out.push(program);
    while let Some(arg) = iter.next() {
        let text = arg.to_string_lossy().to_string();
        if text == "-h" || text == "--profile" || text == "-p" {
            let Some(value) = iter.next() else { break };
            let key = if text == "-p" {
                "PROFILE"
            } else {
                "HYPRMCSR_PROFILE"
            };
            std::env::set_var(key, &value);
            continue;
        }
        if let Some(value) = text.strip_prefix("--profile=") {
            std::env::set_var("HYPRMCSR_PROFILE", value);
            continue;
        }
        out.push(arg);
    }
    out
}

fn dispatch(command: Cmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match command {
        Cmd::Version { json } => cmd_version(json),
        Cmd::CheckDependencies => cmd_check_dependencies(),
        Cmd::Deps { json } => cmd_deps(json),
        Cmd::Setup {
            base_profile,
            force,
        } => cmd_setup(base_profile, force),
        Cmd::Run => cmd_run(),
        Cmd::Destroy => cmd_destroy(),
        Cmd::DeleteOldWorlds { regex, keep } => cmd_delete_worlds(&regex, keep),
        Cmd::RunJar { name, args } => cmd_run_jar(&name, &args),
        Cmd::SetupAudioSplitter {
            action,
            device,
            restart,
            no_restart,
        } => cmd_audio(action, device, restart, no_restart),
        Cmd::Update => cmd_update(),
        Cmd::Status { json } => cmd_status(json),
        Cmd::Profiles { json } => cmd_profiles(json),
        Cmd::Instances { json } => cmd_instances(json),
        Cmd::Config { cmd } => cmd_config(cmd),
        Cmd::Daemon { cmd } => cmd_daemon(cmd),
        Cmd::Session { cmd } => cmd_session(cmd),
        Cmd::Binds { cmd } => cmd_binds(cmd),
        Cmd::Mode { cmd } => cmd_mode(cmd),
        Cmd::State { cmd } => cmd_state(cmd),
        Cmd::Observe { json } => cmd_observe(json),
        Cmd::ToggleMode { mode, force } => cmd_toggle_mode(&mode, force),
        Cmd::ToggleBinds { value } => cmd_toggle_binds(value.as_deref()),
        Cmd::CustomBind { key } => cmd_custom_bind(&key),
        Cmd::InstanceWrapper { args } => cmd_instance_wrapper(&args),
        Cmd::WrapperMonitor => cmd_wrapper_monitor(),
        Cmd::DaemonServe => serve_daemon(),
    }
}

fn paths() -> Result<Paths> {
    Paths::discover(None, Env::from_process())
}

fn serve_daemon() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .try_init();
    let paths = paths()?;
    hyprmcsr::server::spawn_blocking_server(paths)?;
    Ok(0)
}

fn rpc(method: &str, params: Value) -> std::result::Result<Value, Box<dyn std::error::Error>> {
    let paths = paths()?;
    client::ensure_daemon(&paths, Duration::from_secs(10))?;
    Ok(client::call(
        &paths.socket_path(),
        method,
        params,
        Duration::from_secs(60),
    )?)
}

fn print_json(value: &Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(err) => eprintln!("hyprmcsr: cannot encode JSON: {err}"),
    }
}

fn cmd_version(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let info = version::information();
    if json {
        print_json(&serde_json::to_value(&info)?);
    } else {
        println!("{}", info.version);
        if let Some(commit) = info.commit {
            println!("git commit: {commit}");
        }
    }
    Ok(0)
}

fn cmd_check_dependencies() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = load_profile_or_default(&paths)?;
    let report = deps::check(&profile);
    println!("=== Checking hyprmcsr dependencies ===");
    println!("\nRequired dependencies:");
    for dep in &report.required {
        print_dep(dep);
    }
    println!("\nOptional dependencies:");
    for dep in &report.optional {
        print_dep(dep);
    }
    if !report.ok {
        println!("\nMissing required dependencies!");
        return Ok(1);
    }
    println!("\nAll required dependencies are installed.");
    Ok(0)
}

fn print_dep(dep: &deps::Dependency) {
    if dep.found {
        println!("  ✓ {} - {}", dep.name, dep.purpose);
    } else {
        println!(
            "  ✗ {} (missing) - {} - install: {}",
            dep.name, dep.purpose, dep.install_hint
        );
    }
}

fn cmd_deps(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = load_profile_or_default(&paths)?;
    let report = deps::check(&profile);
    if json {
        print_json(&serde_json::to_value(&report)?);
    } else {
        for dep in report.required.iter().chain(report.optional.iter()) {
            print_dep(dep);
        }
    }
    Ok(if report.ok { 0 } else { 1 })
}

fn cmd_setup(
    base_profile: Option<String>,
    force: bool,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    jars::ensure_repositories(&paths)?;
    let name = paths.profile.clone();
    paths::validate_profile_name(&name)?;
    if paths.profile_file.exists() && !force {
        let answer = prompt("Profile exists. Edit it? [y/N]: ", "n");
        if !matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Aborted.");
            return Ok(0);
        }
    }
    let mut profile = match base_profile {
        Some(base) => {
            let file = paths.profile_file_for(&base)?;
            config::load_profile_file(&file)?
        }
        None if paths.profile_file.exists() && !force => config::load_profile(&paths)?,
        None => Profile::template(),
    };

    let flatpak = prompt_bool("Is PrismLauncher installed via Flatpak?", false);
    let instance = prompt("PrismLauncher instance ID (empty to skip): ", "");
    let observe = prompt_bool("Enable state observation?", true);
    let auto_launch = prompt_bool("Auto-launch Minecraft on start?", true);
    let wrapper = prompt_bool("Auto-configure the wrapper command?", true);
    let inner = if wrapper {
        prompt("Inner wrapper command (empty for none): ", "")
    } else {
        String::new()
    };

    let launcher = profile
        .minecraft
        .prism_launcher
        .get_or_insert_with(Default::default);
    launcher.flatpak = Some(flatpak);
    launcher.instance_id = if instance.trim().is_empty() {
        None
    } else {
        Some(instance.trim().to_string())
    };
    launcher.auto_launch = Some(auto_launch);
    launcher.auto_replace_wrapper_command = Some(config::AutoReplaceWrapper {
        enabled: Some(wrapper),
        inner_command: if inner.trim().is_empty() {
            None
        } else {
            Some(inner.trim().to_string())
        },
        extra: BTreeMap::new(),
    });
    profile.minecraft.observe_state = Some(config::ObserveState {
        enabled: Some(observe),
        extra: BTreeMap::new(),
    });

    config::save_profile(&paths, &profile)?;
    println!("Created {}", paths.profile_file.display());
    Ok(0)
}

fn prompt(question: &str, default: &str) -> String {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return default.to_string();
    }
    let value = line.trim();
    if value.is_empty() {
        default.to_string()
    } else {
        value.to_string()
    }
}

fn prompt_bool(question: &str, default: bool) -> bool {
    let hint = if default { "Y/n" } else { "y/N" };
    let value = prompt(
        &format!("{question} [{hint}]: "),
        if default { "y" } else { "n" },
    );
    matches!(value.to_ascii_lowercase().as_str(), "y" | "yes")
}

fn cmd_run() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    let mut result = rpc("session.start", json!({ "startTools": true }))?;
    let _lease = if profile.auto_destroy_on_exit() {
        match client::acquire_lease(&paths.socket_path(), Duration::from_secs(10)) {
            Ok(lease) => Some(lease),
            Err(err) => {
                eprintln!("warning: could not acquire session lease: {err}");
                None
            }
        }
    } else {
        None
    };
    let prism_warning = result
        .get("warnings")
        .and_then(Value::as_array)
        .map(|warnings| {
            warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .map(|text| text.contains("PrismLauncher is running"))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    if prism_warning
        && prompt_bool(
            "PrismLauncher is running. Close it and update the wrapper command?",
            true,
        )
    {
        let configured = rpc("wrapper.configure", json!({ "closeIfRunning": true }))?;
        result["wrapperUpdated"] = configured["updated"].clone();
        if let Some(warnings) = result.get_mut("warnings").and_then(Value::as_array_mut) {
            warnings.retain(|warning| {
                !warning
                    .as_str()
                    .map(|text| text.contains("PrismLauncher is running"))
                    .unwrap_or(false)
            });
        }
    }
    print_session_start(&result);
    if !profile.auto_destroy_on_exit() {
        println!("autoDestroyOnExit is false; session left running.");
        return Ok(0);
    }

    // SAFETY: signal() with a valid handler and constants.
    unsafe {
        libc::signal(libc::SIGINT, stop_handler as *const () as usize);
        libc::signal(libc::SIGTERM, stop_handler as *const () as usize);
    }
    if profile.require_sudo() {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(60));
            if STOP.load(Ordering::SeqCst) {
                break;
            }
            let ok = std::process::Command::new("sudo")
                .arg("-n")
                .arg("true")
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if !ok {
                eprintln!("sudo authentication expired; stopping session.");
                STOP.store(true, Ordering::SeqCst);
                break;
            }
        });
    }
    println!("Press Ctrl+C to end the session.");
    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let stop = rpc("session.stop", json!({}))?;
    if let Some(warnings) = stop.get("warnings").and_then(Value::as_array) {
        for warning in warnings {
            if let Some(text) = warning.as_str() {
                eprintln!("warning: {text}");
            }
        }
    }
    println!("Session stopped.");
    Ok(0)
}

fn print_session_start(result: &Value) {
    if let Some(warnings) = result.get("warnings").and_then(Value::as_array) {
        for warning in warnings {
            if let Some(text) = warning.as_str() {
                eprintln!("warning: {text}");
            }
        }
    }
    if let Some(id) = result.get("autolaunch").and_then(Value::as_str) {
        println!("Autolaunching instance {id}");
    }
    println!("Session running.");
}

fn cmd_destroy() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    if client::is_running(&paths.socket_path()) {
        let result = rpc("session.stop", json!({}))?;
        if let Some(warnings) = result.get("warnings").and_then(Value::as_array) {
            for warning in warnings {
                if let Some(text) = warning.as_str() {
                    eprintln!("warning: {text}");
                }
            }
        }
        println!("Session destroyed.");
        return Ok(0);
    }
    let profile = config::load_profile(&paths)?;
    let hypr = Hyprland::process();
    let store = StateStore::from_paths(&paths);
    let report = session::destroy(&paths, &profile, &hypr, &store, Some(std::process::id()))?;
    for warning in report.warnings {
        eprintln!("warning: {warning}");
    }
    println!("Session destroyed.");
    Ok(0)
}

fn cmd_delete_worlds(
    regex: &str,
    keep: u32,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    let root = resolve_minecraft_root(&paths, &profile)?;
    let deleted = worlds::delete_old_worlds(&root, regex, keep as usize)?;
    if deleted.is_empty() {
        println!("Nothing to delete.");
    } else {
        println!("Deleted {} worlds:", deleted.len());
        for name in deleted {
            println!(" - {name}");
        }
    }
    Ok(0)
}

fn resolve_minecraft_root(paths: &Paths, profile: &Profile) -> Result<PathBuf> {
    let store = StateStore::from_paths(paths);
    if let Some(root) = store
        .read(hyprmcsr_core::state::MINECRAFT_ROOT)?
        .filter(|value| !value.is_empty())
    {
        return Ok(PathBuf::from(root));
    }
    let ids = prism::resolve_instance_ids(paths, profile)?;
    let ctx = PrismContext::resolve(profile, &paths.env);
    if let Some(id) = ids.first() {
        return Ok(ctx.minecraft_root(id));
    }
    Err(Error::Config(
        "minecraft_root is not set; start a session first".to_string(),
    ))
}

fn cmd_run_jar(
    name: &str,
    args: &[String],
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    let run = jars::run_jar(&paths, &profile, name, args)?;
    println!("{} exited with {:?}", run.jar.display(), run.status);
    Ok(0)
}

fn cmd_audio(
    action: Option<String>,
    device: Option<String>,
    restart: bool,
    no_restart: bool,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let action = match action {
        Some(action) => action,
        None => {
            let status = audio::status(&paths.env)?;
            let current = if status.enabled {
                "enabled"
            } else {
                "disabled"
            };
            prompt(
                &format!("Audio splitter is currently {current}. Enable or disable? [{current}]: "),
                current,
            )
        }
    };
    let lowered = action.to_ascii_lowercase();
    let status = if lowered.starts_with('e') {
        audio::enable(&paths.env, device.as_deref())?
    } else if lowered.starts_with('d') {
        audio::disable(&paths.env)?
    } else {
        return Err(format!("invalid action {action:?}; use enable or disable").into());
    };
    println!(
        "Audio splitter {} at {}",
        if status.enabled {
            "enabled"
        } else {
            "disabled"
        },
        status.path
    );
    let should_restart = restart
        || (!no_restart
            && matches!(
                prompt("Restart PipeWire now? [y/N]: ", "n")
                    .to_ascii_lowercase()
                    .as_str(),
                "y" | "yes"
            ));
    if should_restart {
        audio::restart(&paths.env)?;
        println!("PipeWire restarted.");
    }
    Ok(0)
}

fn cmd_update() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let result = hyprmcsr_core::update::update(None)?;
    println!("Updated via {} to {}", result.method, result.version);
    Ok(0)
}

fn cmd_status(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let status = rpc("status", json!({}))?;
    if json {
        print_json(&status);
        return Ok(0);
    }
    let live = &status["liveState"];
    println!("profile:   {}", status["profile"].as_str().unwrap_or(""));
    println!(
        "session:   {}",
        status["session"]["status"].as_str().unwrap_or("")
    );
    println!(
        "state:     {} (world={}, screen={})",
        live["source"].as_str().unwrap_or("none"),
        live["world"].as_str().unwrap_or("none"),
        live["screen"].as_str().unwrap_or("none")
    );
    println!("mode:      {}", status["mode"].as_str().unwrap_or(""));
    println!(
        "binds:     {}",
        if status["bindsEnabled"].as_bool().unwrap_or(false) {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "window:    {}",
        status["window"]["address"].as_str().unwrap_or("none")
    );
    println!(
        "minecraft: {}",
        status["minecraftRoot"].as_str().unwrap_or("none")
    );
    println!(
        "observer:  {} ({})",
        if status["observer"]["observing"].as_bool().unwrap_or(false) {
            "running"
        } else {
            "stopped"
        },
        status["observer"]["source"].as_str().unwrap_or("no source")
    );
    Ok(0)
}

fn cmd_profiles(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let result = rpc("profiles.list", json!({}))?;
    if json {
        print_json(&result);
        return Ok(0);
    }
    if let Some(profiles) = result.get("profiles").and_then(Value::as_array) {
        for profile in profiles {
            let name = profile["name"].as_str().unwrap_or("");
            let current = if profile["isCurrent"].as_bool().unwrap_or(false) {
                "*"
            } else {
                " "
            };
            let default = if profile["isDefault"].as_bool().unwrap_or(false) {
                " (default)"
            } else {
                ""
            };
            let valid = if profile["valid"].as_bool().unwrap_or(false) {
                ""
            } else {
                " [invalid]"
            };
            println!("{current} {name}{default}{valid}");
        }
    }
    Ok(0)
}

fn cmd_instances(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let result = rpc("instances.list", json!({}))?;
    if json {
        print_json(&result);
        return Ok(0);
    }
    let launcher = result["launcher"].as_str().unwrap_or("prism");
    if launcher == "mcsr" {
        println!("launcher: mcsr ({})", result["base"].as_str().unwrap_or(""));
    } else {
        println!(
            "prefix: {} ({})",
            result["prefix"].as_str().unwrap_or(""),
            if result["flatpak"].as_bool().unwrap_or(false) {
                "flatpak"
            } else {
                "native"
            }
        );
    }
    if let Some(instances) = result.get("instances").and_then(Value::as_array) {
        for instance in instances {
            let name = instance["name"].as_str().unwrap_or("");
            let id = instance["id"].as_str().unwrap_or("");
            let label = if name.is_empty() || name == id {
                id.to_string()
            } else {
                format!("{id} ({name})")
            };
            println!(
                "  {}  {}{}",
                label,
                instance["minecraftRoot"].as_str().unwrap_or(""),
                if instance["hasHermes"].as_bool().unwrap_or(false) {
                    "  [hermes]"
                } else {
                    ""
                }
            );
        }
    }
    Ok(0)
}

fn cmd_config(cmd: ConfigCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        ConfigCmd::Validate { name, json } => {
            let result = rpc("config.validate", json!({ "name": name }))?;
            if json {
                print_json(&result);
            } else if result["valid"].as_bool().unwrap_or(false) {
                println!("valid");
                for warning in result["warnings"].as_array().into_iter().flatten() {
                    println!("warning: {}", warning.as_str().unwrap_or(""));
                }
            } else {
                for error in result["errors"].as_array().into_iter().flatten() {
                    eprintln!("error: {}", error.as_str().unwrap_or(""));
                }
                return Ok(1);
            }
            Ok(0)
        }
        ConfigCmd::Get { path, name } => {
            let result = rpc("config.get", json!({ "path": path, "name": name }))?;
            print_json(&result["value"]);
            Ok(0)
        }
        ConfigCmd::Set { path, value, name } => {
            let parsed: Value =
                serde_json::from_str(&value).unwrap_or_else(|_| Value::String(value.clone()));
            let result = rpc(
                "config.set",
                json!({ "path": path, "value": parsed, "name": name }),
            )?;
            print_json(&result["value"]);
            Ok(0)
        }
    }
}

fn cmd_daemon(cmd: DaemonCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    match cmd {
        DaemonCmd::Start => {
            client::ensure_daemon(&paths, Duration::from_secs(10))?;
            println!("daemon started at {}", paths.socket_path().display());
            Ok(0)
        }
        DaemonCmd::Run => serve_daemon(),
        DaemonCmd::Stop => {
            if !client::is_running(&paths.socket_path()) {
                println!("daemon is not running");
                return Ok(0);
            }
            client::stop(&paths.socket_path(), Duration::from_secs(10))?;
            println!("daemon stopped");
            Ok(0)
        }
        DaemonCmd::Status { json } => {
            if !client::is_running(&paths.socket_path()) {
                let value = json!({ "running": false, "socket": paths.socket_path().display().to_string() });
                if json {
                    print_json(&value);
                } else {
                    println!("daemon is not running");
                }
                return Ok(1);
            }
            let value = rpc("daemon.status", json!({}))?;
            if json {
                print_json(&value);
            } else {
                println!("daemon pid: {}", value["pid"]);
                println!("profile:    {}", value["profile"].as_str().unwrap_or(""));
                println!("socket:     {}", value["socket"].as_str().unwrap_or(""));
                println!(
                    "session:    {}",
                    value["session"]["status"].as_str().unwrap_or("")
                );
            }
            Ok(0)
        }
    }
}

fn cmd_session(cmd: SessionCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        SessionCmd::Start {
            no_tools,
            close_prism,
            json,
        } => {
            let result = rpc(
                "session.start",
                json!({ "startTools": !no_tools, "closePrism": close_prism }),
            )?;
            if json {
                print_json(&result);
            } else {
                print_session_start(&result);
            }
            Ok(0)
        }
        SessionCmd::Stop { json } => {
            let result = rpc("session.stop", json!({}))?;
            if json {
                print_json(&result);
            } else {
                println!("Session stopped.");
            }
            Ok(0)
        }
        SessionCmd::Status { json } => {
            let result = rpc("session.status", json!({}))?;
            if json {
                print_json(&result);
            } else {
                println!("{}", result["session"]["status"].as_str().unwrap_or(""));
            }
            Ok(0)
        }
    }
}

fn cmd_binds(cmd: BindsCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        BindsCmd::List { json } => {
            let result = rpc("binds.list", json!({}))?;
            if json {
                print_json(&result);
            } else {
                println!("toggle: {}", result["toggleBinds"].as_str().unwrap_or(""));
                if let Some(modes) = result["modeSwitch"].as_object() {
                    for (mode, key) in modes {
                        println!("mode {mode}: {}", key.as_str().unwrap_or(""));
                    }
                }
                if let Some(custom) = result["custom"].as_object() {
                    for (key, value) in custom {
                        println!("custom {key}: {}", value);
                    }
                }
            }
            Ok(0)
        }
        BindsCmd::Set { kind, key, value } => {
            let value = value
                .map(|value| serde_json::from_str::<Value>(&value).unwrap_or(Value::String(value)));
            let result = rpc(
                "binds.set",
                json!({ "kind": kind, "key": key, "value": value }),
            )?;
            print_json(&result);
            Ok(0)
        }
        BindsCmd::Remove { kind, key } => {
            let result = rpc("binds.remove", json!({ "kind": kind, "key": key }))?;
            print_json(&result);
            Ok(0)
        }
    }
}

fn cmd_mode(cmd: ModeCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        ModeCmd::Get { json } => {
            let result = rpc("mode.get", json!({}))?;
            if json {
                print_json(&result);
            } else {
                println!("mode: {}", result["mode"].as_str().unwrap_or(""));
                println!(
                    "available: {}",
                    result["available"]
                        .as_array()
                        .map(|values| values
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", "))
                        .unwrap_or_default()
                );
            }
            Ok(0)
        }
        ModeCmd::Set { mode, force } => {
            let result = rpc("mode.set", json!({ "mode": mode, "force": force }))?;
            if result["changed"].as_bool().unwrap_or(false) {
                println!("mode: {}", result["mode"].as_str().unwrap_or(""));
            } else if let Some(reason) = result["blocked"].as_str() {
                println!("mode switch ignored: {reason}");
            } else {
                println!("mode unchanged: {}", result["mode"].as_str().unwrap_or(""));
            }
            Ok(0)
        }
        ModeCmd::Apply { mode, json } => {
            let result = rpc("mode.apply", json!({ "mode": mode }))?;
            if json {
                print_json(&result);
            } else {
                println!(
                    "applied: {} (previous: {})",
                    result["mode"].as_str().unwrap_or(""),
                    result["previous"].as_str().unwrap_or("")
                );
            }
            Ok(0)
        }
    }
}

fn cmd_state(cmd: StateCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        StateCmd::Get { json } => {
            let result = rpc("state.get", json!({}))?;
            if json {
                print_json(&result);
            } else {
                print_json(&result["liveState"]);
            }
            Ok(0)
        }
        StateCmd::Watch { json } => watch_state(json),
    }
}

fn watch_state(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    client::ensure_daemon(&paths, Duration::from_secs(10))?;
    if let Ok(initial) = rpc("state.get", json!({})) {
        if json {
            print_json(&initial["liveState"]);
        } else {
            println!("initial: {}", initial["liveState"]);
        }
    }
    let mut stream = std::os::unix::net::UnixStream::connect(paths.socket_path())?;
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "state.watch", "params": {} });
    stream.write_all(request.to_string().as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(method) = value.get("method").and_then(Value::as_str) else {
            continue;
        };
        if method != "event.state" {
            continue;
        }
        let params = &value["params"];
        if json {
            print_json(params);
        } else {
            println!(
                "{} world={} screen={} actions={}",
                params["source"].as_str().unwrap_or("?"),
                params["world"].as_str().unwrap_or("none"),
                params["screen"].as_str().unwrap_or("none"),
                params["actions"].as_array().map(|a| a.len()).unwrap_or(0)
            );
        }
    }
    Ok(0)
}

fn cmd_observe(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    let store = StateStore::from_paths(&paths);
    let mut engine = Engine::new(paths.clone(), profile, Hyprland::process());
    engine.set_observing(true);
    let engine = std::sync::Arc::new(std::sync::Mutex::new(engine));
    session::write_observer_pid(&store, std::process::id())?;
    let _handle = spawn_observer(engine, move |event| {
        if json {
            let value = json!({
                "source": event.source,
                "world": event.world,
                "screen": event.screen,
                "legacy": event.legacy,
                "actions": event.actions,
            });
            print_json(&value);
        } else {
            println!(
                "state: {} world={} screen={} actions={:?}",
                event.source,
                event.world.as_deref().unwrap_or("none"),
                event.screen.as_deref().unwrap_or("none"),
                event.actions
            );
        }
    });
    println!("Observing state; press Ctrl+C to stop.");
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn cmd_toggle_mode(
    mode: &str,
    force: bool,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let force = force || std::env::var("HYPRMCSR_FORCE_MODE").ok().as_deref() == Some("1");
    let result = rpc("mode.set", json!({ "mode": mode, "force": force }))?;
    if let Some(reason) = result["blocked"].as_str() {
        eprintln!("mode switch ignored: {reason}");
    }
    Ok(0)
}

fn cmd_toggle_binds(value: Option<&str>) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let enabled = match value {
        Some("1") => Some(true),
        Some("0") => Some(false),
        Some(other) => {
            return Err(format!("invalid argument {other:?}; only 0 or 1 are allowed").into())
        }
        None => None,
    };
    rpc("binds.toggle", json!({ "enabled": enabled }))?;
    Ok(0)
}

fn cmd_custom_bind(key: &str) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    rpc("binds.custom", json!({ "key": key }))?;
    Ok(0)
}

fn cmd_instance_wrapper(args: &[String]) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let _profile = config::load_profile(&paths)?;
    let store = StateStore::from_paths(&paths);
    hyprmcsr_core::wrapper::instance_wrapper(&paths, &store, args)?;
    Ok(0)
}

fn cmd_wrapper_monitor() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    let hypr = Hyprland::process();
    hyprmcsr_core::wrapper::monitor(&paths, &profile, &hypr)?;
    Ok(0)
}

fn load_profile_or_default(paths: &Paths) -> Result<Profile> {
    match config::load_profile(paths) {
        Ok(profile) => Ok(profile),
        Err(_) if !paths.profile_file.exists() => Ok(Profile::default()),
        Err(err) => Err(err),
    }
}
