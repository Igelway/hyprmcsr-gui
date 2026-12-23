use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::{CommandFactory, Parser, Subcommand};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use hyprmcsr_core::client;
use hyprmcsr_core::config::{self, Profile, ProjectorLayout, ProjectorWidget};
use hyprmcsr_core::hyprland::Hyprland;
use hyprmcsr_core::mcsrlauncher;
use hyprmcsr_core::observer::{Engine, spawn_observer};
use hyprmcsr_core::paths::{self, Env, Paths};
use hyprmcsr_core::prism::{self, PrismContext};
use hyprmcsr_core::projector::ClientOptions;
use hyprmcsr_core::projector_calc::{self, CalculatorInput, CalculatorReport};
use hyprmcsr_core::protocol::{
    Binds, BindsCustomReport, BindsToggleReport, ConfigValue, DaemonStatus, Instances,
    ModeApplyReport, ModeGetReport, ModeSetReport, Profiles, Request, SessionStartReport,
    SessionStatusReport, SessionStopReport, StateGetReport, Status, ValidateReport, WrapperReport,
};
use hyprmcsr_core::state::StateStore;
use hyprmcsr_core::{Error, Result, audio, deps, jars, programs, session, version, worlds};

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
        /// Float the helper window once it maps (best effort, Hyprland only).
        #[arg(long)]
        float: bool,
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
    /// Check for or apply a hyprmcsr update
    Update {
        /// Only report whether a newer release exists; do not install.
        #[arg(long)]
        check: bool,
        /// Machine-readable JSON output.
        #[arg(long)]
        json: bool,
        /// Include prerelease versions.
        #[arg(long)]
        prerelease: bool,
        /// Do not offer versions newer than this one.
        #[arg(long)]
        pin: Option<String>,
        /// Ignore this exact version.
        #[arg(long)]
        skip: Option<String>,
        /// Ignore the short-lived update-check cache.
        #[arg(long)]
        refresh: bool,
        /// Install a downloaded .deb with pkexec after explicit consent.
        #[arg(long)]
        install: bool,
    },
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
    /// Restore a launcher wrapper previously written by hyprmcsr
    Wrapper {
        #[command(subcommand)]
        cmd: WrapperCmd,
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
    /// Projector geometry tools (standalone, no profile)
    Projector {
        #[command(subcommand)]
        cmd: ProjectorCmd,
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
enum WrapperCmd {
    /// Put back the MCSR Launcher instance values saved before the wrapper was written
    Restore,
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

#[derive(Subcommand)]
enum ProjectorCmd {
    /// Calculate widget source/destination rects for an explicit geometry
    Calc {
        /// Game-window size in pixels, WxH.
        #[arg(long, value_parser = parse_size)]
        window: (u32, u32),
        /// Projector/output monitor size in pixels, WxH.
        #[arg(long, value_parser = parse_size)]
        monitor: (u32, u32),
        /// Configured GUI scale: auto (0) or 1-4.
        #[arg(long, default_value = "auto", value_parser = parse_gui_scale)]
        gui_scale: u32,
        /// Force the Unicode font (raises an odd effective scale).
        #[arg(long)]
        force_unicode_font: bool,
        /// The mode runs on a virtual (headless) output.
        #[arg(long)]
        virtual_output: bool,
        /// The game window is on the projector's own output (default true).
        #[arg(
            long,
            default_value_t = true,
            num_args = 0..=1,
            default_missing_value = "true",
            action = clap::ArgAction::Set
        )]
        game_on_this_output: bool,
        /// Widget placement: auto, left-right or above-below.
        #[arg(long, default_value = "auto", value_parser = parse_layout)]
        layout: ProjectorLayout,
        /// Widget to include, in draw order; repeat to select or reorder.
        #[arg(long = "widget")]
        widgets: Vec<String>,
        /// Machine-readable JSON output.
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
            // SAFETY: normalize_args runs from main before any thread is spawned.
            unsafe { std::env::set_var(key, &value) };
            continue;
        }
        if let Some(value) = text.strip_prefix("--profile=") {
            // SAFETY: normalize_args runs from main before any thread is spawned.
            unsafe { std::env::set_var("HYPRMCSR_PROFILE", value) };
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
        Cmd::RunJar { name, float, args } => cmd_run_jar(&name, &args, float),
        Cmd::SetupAudioSplitter {
            action,
            device,
            restart,
            no_restart,
        } => cmd_audio(action, device, restart, no_restart),
        Cmd::Update {
            check,
            json,
            prerelease,
            pin,
            skip,
            refresh,
            install,
        } => cmd_update(check, json, prerelease, pin, skip, refresh, install),
        Cmd::Status { json } => cmd_status(json),
        Cmd::Profiles { json } => cmd_profiles(json),
        Cmd::Instances { json } => cmd_instances(json),
        Cmd::Wrapper { cmd } => cmd_wrapper(cmd),
        Cmd::Config { cmd } => cmd_config(cmd),
        Cmd::Daemon { cmd } => cmd_daemon(cmd),
        Cmd::Session { cmd } => cmd_session(cmd),
        Cmd::Binds { cmd } => cmd_binds(cmd),
        Cmd::Mode { cmd } => cmd_mode(cmd),
        Cmd::State { cmd } => cmd_state(cmd),
        Cmd::Projector { cmd } => cmd_projector(cmd),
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

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .try_init();
}

fn serve_daemon() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    init_tracing();
    let paths = paths()?;
    let exit = hyprmcsr::server::spawn_blocking_server(paths)?;
    match exit {
        hyprmcsr::server::Exit::Stopped => Ok(0),
        hyprmcsr::server::Exit::Restart(binary) => {
            let args: Vec<OsString> = std::env::args_os().skip(1).collect();
            // The runtime and the daemon lock are dropped by now. `exec` keeps
            // the pid, the socket path and the environment (HYPRMCSR_PROFILE,
            // PATH of the caller). It only returns on error.
            let error = Command::new(&binary).args(&args).exec();
            tracing::error!(
                path = %binary.display(),
                %error,
                "cannot exec the new daemon binary"
            );
            eprintln!(
                "hyprmcsr: cannot restart the daemon from {}: {error}",
                binary.display()
            );
            Ok(1)
        }
    }
}

fn rpc<T: DeserializeOwned>(
    request: Request,
) -> std::result::Result<T, Box<dyn std::error::Error>> {
    let paths = paths()?;
    client::ensure_daemon(&paths, Duration::from_secs(10))?;
    Ok(client::request(
        &paths.socket_path(),
        &request,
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

    let detected_base = mcsrlauncher::detect_base_dir(&paths.env);
    let backend = prompt_backend(
        profile.minecraft.launcher.as_deref(),
        detected_base.as_deref(),
    );
    profile.minecraft.launcher = Some(backend.to_string());

    if backend == "mcsr" {
        configure_mcsr_setup(&paths, &mut profile, detected_base.as_deref());
    } else {
        configure_prism_setup(&mut profile);
    }

    config::save_profile(&paths, &profile)?;
    println!("Created {}", paths.profile_file.display());
    Ok(0)
}

fn prompt_backend(current: Option<&str>, detected: Option<&Path>) -> &'static str {
    let explicit = current.is_some_and(|value| !value.trim().is_empty());
    let default_mcsr = current.is_some_and(|value| value.eq_ignore_ascii_case("mcsr"))
        || (!explicit && detected.is_some());
    let detected_hint = match detected {
        Some(path) => format!(" (MCSR Launcher found at {})", path.display()),
        None => String::new(),
    };
    let default = if default_mcsr { "2" } else { "1" };
    loop {
        let answer = prompt(
            &format!(
                "Minecraft launcher [1] PrismLauncher [2] MCSR Launcher{detected_hint} [{default}]: "
            ),
            default,
        );
        match answer.trim().to_ascii_lowercase().as_str() {
            "1" | "prism" | "prismlauncher" | "prism launcher" => return "prism",
            "2" | "mcsr" | "mcsrlauncher" | "mcsr launcher" => return "mcsr",
            _ => eprintln!("Please enter 1 or 2."),
        }
    }
}

fn configure_prism_setup(profile: &mut Profile) {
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
    launcher.instance_id = non_empty(&instance);
    launcher.auto_launch = Some(auto_launch);
    launcher.auto_replace_wrapper_command = Some(config::AutoReplaceWrapper {
        enabled: Some(wrapper),
        inner_command: non_empty(&inner),
        extra: BTreeMap::new(),
    });
    profile.minecraft.observe_state = Some(config::ObserveState {
        enabled: Some(observe),
        extra: BTreeMap::new(),
    });
}

fn configure_mcsr_setup(paths: &Paths, profile: &mut Profile, detected_base: Option<&Path>) {
    let mut mcsr = profile.minecraft.mcsr_launcher.take().unwrap_or_default();
    let base_default = mcsr
        .base_dir()
        .map(str::to_string)
        .or_else(|| detected_base.map(|path| path.display().to_string()))
        .unwrap_or_default();
    let base_hint = if base_default.is_empty() {
        "detect".to_string()
    } else {
        base_default.clone()
    };
    let base = prompt(
        &format!("MCSR base folder (the folder containing launcher/) [{base_hint}]: "),
        &base_default,
    );
    let base_path = paths::expand_tilde(base.trim(), &paths.env);

    let launcher_default = mcsr
        .launcher()
        .map(str::to_string)
        .or_else(|| mcsrlauncher::detect_launcher(&base_path))
        .unwrap_or_default();
    let launcher_hint = if launcher_default.is_empty() {
        "none detected".to_string()
    } else {
        launcher_default.clone()
    };
    let launcher = prompt(
        &format!("MCSR launcher (.jar, start-mcsrlauncher.sh or java command) [{launcher_hint}]: "),
        &launcher_default,
    );

    let instances = if base.trim().is_empty() {
        Vec::new()
    } else {
        mcsrlauncher::list_instances(&mcsrlauncher::McsrContext {
            base_dir: base_path.clone(),
        })
    };
    if !instances.is_empty() {
        println!("MCSR instances in {}:", base_path.display());
        for instance in &instances {
            println!("  {} ({})", instance.id, instance.name);
        }
    }
    let instance_default = mcsr
        .instance_id()
        .map(str::to_string)
        .or_else(|| instances.first().map(|instance| instance.id.clone()))
        .unwrap_or_default();
    let instance = prompt("MCSR instance ID (empty to skip): ", &instance_default);

    let observe = prompt_bool("Enable state observation?", true);
    let auto_launch = prompt_bool("Auto-launch the MCSR instance on start?", true);
    let wrapper = prompt_bool("Configure the MCSR Launcher wrapper automatically?", true);
    let inner = if wrapper {
        prompt("Inner wrapper command (empty for none): ", "")
    } else {
        String::new()
    };

    mcsr.base_dir = non_empty(&base);
    mcsr.launcher = non_empty(&launcher);
    mcsr.instance_id = non_empty(&instance);
    mcsr.auto_launch = Some(auto_launch);
    mcsr.manage_wrapper = Some(wrapper);
    mcsr.wrapper_inner_command = non_empty(&inner);
    profile.minecraft.mcsr_launcher = Some(mcsr);
    profile.minecraft.observe_state = Some(config::ObserveState {
        enabled: Some(observe),
        extra: BTreeMap::new(),
    });
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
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
    let mut result: SessionStartReport = rpc(Request::SessionStart {
        start_tools: Some(true),
        close_prism: None,
    })?;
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
        .warnings
        .iter()
        .any(|warning| warning.contains("PrismLauncher is running"));
    if prism_warning
        && prompt_bool(
            "PrismLauncher is running. Close it and update the wrapper command?",
            true,
        )
    {
        let configured: WrapperReport = rpc(Request::WrapperConfigure {
            close_if_running: Some(true),
        })?;
        result.wrapper_updated = configured.updated.as_u64().unwrap_or(0) as usize;
        result
            .warnings
            .retain(|warning| !warning.contains("PrismLauncher is running"));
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
    println!("Press Ctrl+C to end the session.");
    while !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let stop: SessionStopReport = rpc(Request::SessionStop {})?;
    for warning in stop.warnings {
        eprintln!("warning: {warning}");
    }
    println!("Session stopped.");
    Ok(0)
}

fn print_session_start(result: &SessionStartReport) {
    for warning in &result.warnings {
        eprintln!("warning: {warning}");
    }
    if let Some(id) = &result.autolaunch {
        println!("Autolaunching instance {id}");
    }
    println!("Session running.");
}

fn cmd_destroy() -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    if client::is_running(&paths.socket_path()) {
        let result: SessionStopReport = rpc(Request::SessionStop {})?;
        for warning in result.warnings {
            eprintln!("warning: {warning}");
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
    float: bool,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    let profile = config::load_profile(&paths)?;
    if !float {
        let run = jars::run_jar(&paths, &profile, name, args)?;
        println!("{} exited with {:?}", run.jar.display(), run.status);
        return Ok(0);
    }

    let mut spawned = jars::spawn_jar(&paths, &profile, name, args)?;
    let pid = spawned.child.id();
    let helper_name = name.to_string();
    // The window maps after the JVM starts, so prepare it from a short-lived
    // thread while the main thread waits for the jar to exit.
    std::thread::spawn(move || {
        let hypr = Hyprland::process();
        if !programs::float_window_for_pid(&hypr, pid, 300) {
            eprintln!("could not float the {helper_name} window");
        }
    });
    let status = spawned.child.wait()?;
    println!("{} exited with {:?}", spawned.jar.display(), status.code());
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

fn cmd_update(
    check: bool,
    json: bool,
    prerelease: bool,
    pin: Option<String>,
    skip: Option<String>,
    refresh: bool,
    install: bool,
) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let mut options = hyprmcsr_core::update::CheckOptions::from_env();
    if prerelease {
        options.include_prerelease = true;
    }
    if pin.is_some() {
        options.pin = pin;
    }
    if skip.is_some() {
        options.skip = skip;
    }
    options.refresh = refresh;

    if check {
        let report = hyprmcsr_core::update::check(&options)?;
        if json {
            print_json(&serde_json::to_value(&report)?);
        } else {
            println!("current: {}", report.current);
            println!("latest:  {}", report.latest);
            if report.available {
                println!("status:  update available ({})", report.install_kind.kind);
                if let Some(asset) = &report.asset {
                    println!("asset:   {asset}");
                }
            } else {
                println!("status:  up to date");
            }
            if let Some(note) = &report.note {
                println!("note:    {note}");
            }
            println!("{}", report.recommendation);
        }
        return Ok(0);
    }

    let apply = hyprmcsr_core::update::ApplyOptions {
        check: options,
        install_deb: install,
    };
    let report = hyprmcsr_core::update::apply(&apply)?;
    if json {
        print_json(&serde_json::to_value(&report)?);
        return Ok(0);
    }
    println!("{}", report.message);
    if let Some(command) = &report.command {
        println!("  {command}");
    }
    if let Some(backup) = &report.backup {
        println!("Previous file kept at {backup}");
    }
    Ok(0)
}

fn cmd_status(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let status: Status = rpc(Request::Status {})?;
    if json {
        print_json(&serde_json::to_value(&status)?);
        return Ok(0);
    }
    println!("profile:   {}", status.profile);
    println!("session:   {}", status.session.status);
    println!(
        "state:     {} (world={}, screen={})",
        status.live_state.source.as_deref().unwrap_or("none"),
        status.live_state.world.as_deref().unwrap_or("none"),
        status.live_state.screen.as_deref().unwrap_or("none")
    );
    println!("mode:      {}", status.mode.as_deref().unwrap_or(""));
    println!(
        "binds:     {}",
        if status.binds_enabled {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "window:    {}",
        status.window.address.as_deref().unwrap_or("none")
    );
    println!(
        "minecraft: {}",
        status.minecraft_root.as_deref().unwrap_or("none")
    );
    println!(
        "observer:  {} ({})",
        if status.observer.observing {
            "running"
        } else {
            "stopped"
        },
        status.observer.source.as_deref().unwrap_or("no source")
    );
    Ok(0)
}

fn cmd_profiles(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let result: Profiles = rpc(Request::ProfilesList {})?;
    if json {
        print_json(&serde_json::to_value(&result)?);
        return Ok(0);
    }
    for profile in result.profiles {
        let current = if profile.is_current { "*" } else { " " };
        let default = if profile.is_default { " (default)" } else { "" };
        let valid = if profile.valid { "" } else { " [invalid]" };
        println!("{current} {}{default}{valid}", profile.name);
    }
    Ok(0)
}

fn cmd_instances(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let result: Instances = rpc(Request::InstancesList {})?;
    if json {
        print_json(&serde_json::to_value(&result)?);
        return Ok(0);
    }
    if result.launcher == "mcsr" {
        println!("launcher: mcsr ({})", result.base);
    } else {
        println!(
            "prefix: {} ({})",
            result.prefix,
            if result.flatpak { "flatpak" } else { "native" }
        );
    }
    for instance in &result.instances {
        let name = if instance.name.is_empty() || instance.name == instance.id {
            instance.id.clone()
        } else {
            format!("{} ({})", instance.id, instance.name)
        };
        println!(
            "  {}  {}{}",
            name,
            instance.minecraft_root,
            if instance.has_hermes {
                "  [hermes]"
            } else {
                ""
            }
        );
    }
    Ok(0)
}

fn cmd_wrapper(cmd: WrapperCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        WrapperCmd::Restore => {
            let paths = paths()?;
            let profile = config::load_profile(&paths)?;
            if profile.minecraft.launcher() != config::LauncherBackend::Mcsr {
                return Err("wrapper restore only applies to the MCSR Launcher backend".into());
            }
            let restored =
                mcsrlauncher::restore_wrapper(&paths, &profile, &session::binary_path())?;
            if restored {
                println!("Restored the MCSR Launcher instance values.");
            } else {
                println!("No matching hyprmcsr MCSR wrapper backup was found to restore.");
            }
            Ok(0)
        }
    }
}

fn cmd_config(cmd: ConfigCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        ConfigCmd::Validate { name, json } => {
            let result: ValidateReport = rpc(Request::ConfigValidate { name })?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else if result.valid {
                println!("valid");
                for warning in result.warnings {
                    println!("warning: {warning}");
                }
            } else {
                for error in result.errors {
                    eprintln!("error: {error}");
                }
                return Ok(1);
            }
            Ok(0)
        }
        ConfigCmd::Get { path, name } => {
            let result: ConfigValue = rpc(Request::ConfigGet { name, path })?;
            print_json(&result.value);
            Ok(0)
        }
        ConfigCmd::Set { path, value, name } => {
            let parsed: Value =
                serde_json::from_str(&value).unwrap_or_else(|_| Value::String(value.clone()));
            let result: ConfigValue = rpc(Request::ConfigSet {
                path,
                value: parsed,
                name,
            })?;
            print_json(&result.value);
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
            let value: DaemonStatus = rpc(Request::DaemonStatus {})?;
            if json {
                print_json(&serde_json::to_value(&value)?);
            } else {
                println!("daemon pid: {}", value.pid);
                println!("profile:    {}", value.profile);
                println!("socket:     {}", value.socket);
                println!("session:    {}", value.session.status);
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
            let result: SessionStartReport = rpc(Request::SessionStart {
                start_tools: Some(!no_tools),
                close_prism: Some(close_prism),
            })?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                print_session_start(&result);
            }
            Ok(0)
        }
        SessionCmd::Stop { json } => {
            let result: SessionStopReport = rpc(Request::SessionStop {})?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                for warning in result.warnings {
                    eprintln!("warning: {warning}");
                }
                println!("Session stopped.");
            }
            Ok(0)
        }
        SessionCmd::Status { json } => {
            let result: SessionStatusReport = rpc(Request::SessionStatus {})?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                println!("{}", result.session.status);
            }
            Ok(0)
        }
    }
}

fn cmd_binds(cmd: BindsCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        BindsCmd::List { json } => {
            let result: Binds = rpc(Request::BindsList {})?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                println!("toggle: {}", result.toggle_binds.as_deref().unwrap_or(""));
                for (mode, key) in &result.mode_switch {
                    println!("mode {mode}: {key}");
                }
                if let Some(custom) = result.custom.as_object() {
                    for (key, value) in custom {
                        println!("custom {key}: {value}");
                    }
                }
            }
            Ok(0)
        }
        BindsCmd::Set { kind, key, value } => {
            let value = value
                .map(|value| serde_json::from_str::<Value>(&value).unwrap_or(Value::String(value)));
            let result: Binds = rpc(Request::BindsSet { kind, key, value })?;
            print_json(&serde_json::to_value(&result)?);
            Ok(0)
        }
        BindsCmd::Remove { kind, key } => {
            let result: Binds = rpc(Request::BindsRemove { kind, key })?;
            print_json(&serde_json::to_value(&result)?);
            Ok(0)
        }
    }
}

fn cmd_mode(cmd: ModeCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        ModeCmd::Get { json } => {
            let result: ModeGetReport = rpc(Request::ModeGet {})?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                println!("mode: {}", result.mode);
                println!("available: {}", result.available.join(", "));
            }
            Ok(0)
        }
        ModeCmd::Set { mode, force } => {
            let result: ModeSetReport = rpc(Request::ModeSet {
                mode,
                force: Some(force),
            })?;
            if result.changed {
                println!("mode: {}", result.mode);
            } else if let Some(reason) = result.blocked {
                println!("mode switch ignored: {reason}");
            } else {
                println!("mode unchanged: {}", result.mode);
            }
            Ok(0)
        }
        ModeCmd::Apply { mode, json } => {
            let result: ModeApplyReport = rpc(Request::ModeApply { mode })?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                println!("applied: {} (previous: {})", result.mode, result.previous);
            }
            Ok(0)
        }
    }
}

fn cmd_state(cmd: StateCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        StateCmd::Get { json } => {
            let result: StateGetReport = rpc(Request::StateGet {})?;
            if json {
                print_json(&serde_json::to_value(&result)?);
            } else {
                print_json(&serde_json::to_value(&result.live_state)?);
            }
            Ok(0)
        }
        StateCmd::Watch { json } => watch_state(json),
    }
}

fn cmd_projector(cmd: ProjectorCmd) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    match cmd {
        ProjectorCmd::Calc {
            window,
            monitor,
            gui_scale,
            force_unicode_font,
            virtual_output,
            game_on_this_output,
            layout,
            widgets,
            json,
        } => {
            let mut input = CalculatorInput::new(window, monitor);
            input.client = ClientOptions {
                gui_scale,
                force_unicode_font,
            };
            input.virtual_output = virtual_output;
            input.projector_on_game_monitor = game_on_this_output;
            input.layout = layout;
            let names: Vec<String> = if widgets.is_empty() {
                config::DEFAULT_PROJECTOR_WIDGETS
                    .iter()
                    .map(|name| (*name).to_string())
                    .collect()
            } else {
                widgets
            };
            input.setup.widgets = names
                .into_iter()
                .map(|name| ProjectorWidget {
                    name,
                    ..ProjectorWidget::default()
                })
                .collect();
            let report = projector_calc::calculate(&input);
            if json {
                print_json(&serde_json::to_value(&report)?);
            } else {
                print_projector_report(&report);
            }
            Ok(0)
        }
    }
}

fn print_projector_report(report: &CalculatorReport) {
    println!("effective GUI scale: {}", report.effective_gui_scale);
    match report.reserved_game_rect {
        Some([x, y, w, h]) => println!("reserved game rect: [{x}, {y}, {w}, {h}]"),
        None => println!("reserved game rect: none"),
    }
    println!("free regions: {}", report.free_regions.len());
    for [x, y, w, h] in &report.free_regions {
        println!("  [{x}, {y}, {w}, {h}]");
    }

    println!();
    let name_width = report
        .widgets
        .iter()
        .map(|widget| widget.name.len())
        .max()
        .unwrap_or(0)
        .max("widget".len());
    println!(
        "{:<name_width$}  {:<26}  {:<12}  destination (projector px)",
        "widget", "source (game px)", "placement"
    );
    for widget in &report.widgets {
        let [sx, sy, sw, sh] = widget.source_rect;
        let source = format!("[{sx}, {sy}, {sw}, {sh}]");
        let destination = match widget.destination {
            Some([x, y, w, h]) => format!("[{x}, {y}, {w}, {h}]"),
            None => "dropped".to_string(),
        };
        println!(
            "{:<name_width$}  {:<26}  {:<12}  {}",
            widget.name,
            source,
            widget.placement.label(),
            destination
        );
    }

    println!();
    if report.warnings.is_empty() {
        println!("warnings: none");
        return;
    }
    println!("warnings:");
    for warning in &report.warnings {
        println!("  - {warning}");
    }
}

fn parse_size(value: &str) -> std::result::Result<(u32, u32), String> {
    let (width, height) = value
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WxH, got {value:?}"))?;
    let width = width
        .parse::<u32>()
        .map_err(|_| format!("invalid width in {value:?}"))?;
    let height = height
        .parse::<u32>()
        .map_err(|_| format!("invalid height in {value:?}"))?;
    if width == 0 || height == 0 {
        return Err(format!("width and height must be positive, got {value:?}"));
    }
    Ok((width, height))
}

fn parse_gui_scale(value: &str) -> std::result::Result<u32, String> {
    if value.eq_ignore_ascii_case("auto") {
        return Ok(0);
    }
    let scale = value
        .parse::<u32>()
        .map_err(|_| format!("GUI scale must be auto or 0-4, got {value:?}"))?;
    if scale > 4 {
        return Err(format!("GUI scale must be auto or 0-4, got {value:?}"));
    }
    Ok(scale)
}

fn parse_layout(value: &str) -> std::result::Result<ProjectorLayout, String> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(ProjectorLayout::Auto),
        "left-right" | "leftright" | "left_right" => Ok(ProjectorLayout::LeftRight),
        "above-below" | "abovebelow" | "above_below" => Ok(ProjectorLayout::AboveBelow),
        other => Err(format!(
            "layout must be auto, left-right or above-below, got {other:?}"
        )),
    }
}

fn watch_state(json: bool) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let paths = paths()?;
    client::ensure_daemon(&paths, Duration::from_secs(10))?;
    if let Ok(initial) = rpc::<StateGetReport>(Request::StateGet {}) {
        if json {
            print_json(&serde_json::to_value(&initial.live_state)?);
        } else {
            println!("initial: {}", serde_json::to_value(&initial.live_state)?);
        }
    }
    let mut stream = std::os::unix::net::UnixStream::connect(paths.socket_path())?;
    let request = client::wire_request(&Request::StateWatch {})?;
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
    let result: ModeSetReport = rpc(Request::ModeSet {
        mode: mode.to_string(),
        force: Some(force),
    })?;
    if let Some(reason) = result.blocked {
        eprintln!("mode switch ignored: {reason}");
    }
    Ok(0)
}

fn cmd_toggle_binds(value: Option<&str>) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let enabled = match value {
        Some("1") => Some(true),
        Some("0") => Some(false),
        Some(other) => {
            return Err(format!("invalid argument {other:?}; only 0 or 1 are allowed").into());
        }
        None => None,
    };
    let _: BindsToggleReport = rpc(Request::BindsToggle { enabled })?;
    Ok(0)
}

fn cmd_custom_bind(key: &str) -> std::result::Result<i32, Box<dyn std::error::Error>> {
    let _: BindsCustomReport = rpc(Request::BindsCustom {
        key: key.to_string(),
    })?;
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
    init_tracing();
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
