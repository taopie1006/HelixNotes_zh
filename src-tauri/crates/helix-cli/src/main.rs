//! Sync a HelixNotes vault folder with a WebDAV server without the desktop app. It runs the same
//! engine as the app, so conflict copies, the sync state and every safety check behave the same.
//!
//! Exit codes: 0 done, 1 failed, 2 bad usage, 3 another sync is already running on this vault, 4 the
//! sync stopped to protect the notes (it would have deleted most of them).

mod normalize;
mod note;
mod progress;
mod report;

use clap::{Args, Parser, Subcommand};
use fs4::FileExt;
use helix_sync::sync::{
    find_conflict_copies, forget_baseline, sync_vault_with_events, test_connection, DeletionGuard,
    SyncHost, SyncSummary, WebdavConfig, EMPTY_LISTING_STOP, INVALID_MANIFEST, PROTECTED_STOP,
};
use helix_sync::vault::operations::{helixnotes_dir, replace_file_atomically};
use progress::Reporter;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PASSWORD_ENV: &str = "HELIXNOTES_WEBDAV_PASSWORD";

#[derive(Parser)]
#[command(
    name = "helixnotes-cli",
    version,
    about = "Sync a HelixNotes vault with a WebDAV server, without the desktop app",
    after_help = "Settings come from flags, else the environment, else the env file (--env-file, \
                  or ./.env). The password is read from --password-file, or else from \
                  HELIXNOTES_WEBDAV_PASSWORD, so it never shows up in the process list.\n\
                  Exit codes: 0 done, 1 failed, 2 bad usage, 3 another sync is running, \
                  4 stopped to protect your notes."
)]
struct Cli {
    #[command(flatten)]
    server: Server,
    /// Print results as JSON, one object per line; errors too
    #[arg(long, global = true)]
    json: bool,
    /// File of HELIXNOTES_* settings, one KEY=value per line [default: ./.env if it exists]
    #[arg(long, global = true, value_name = "FILE")]
    env_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Server {
    /// WebDAV folder URL
    #[arg(long, env = "HELIXNOTES_WEBDAV_URL", global = true)]
    url: Option<String>,
    /// WebDAV username (leave out for a server without login)
    #[arg(long, env = "HELIXNOTES_WEBDAV_USERNAME", global = true)]
    username: Option<String>,
    /// File holding the WebDAV password
    #[arg(long, env = "HELIXNOTES_WEBDAV_PASSWORD_FILE", global = true)]
    password_file: Option<PathBuf>,
    /// Folders to list on the server at once (default 6); 1 goes one at a time, for a server
    /// that dislikes concurrent requests
    #[arg(
        long,
        env = "HELIXNOTES_LIST_PARALLEL",
        global = true,
        value_parser = clap::value_parser!(u64).range(1..=16),
        value_name = "N"
    )]
    list_parallel: Option<u64>,
}

#[derive(Args)]
struct VaultArg {
    /// The vault folder. Without it, the current folder is used if it is a vault's root (it has
    /// a .helixnotes folder); nothing is searched for further up
    #[arg(long, env = "HELIXNOTES_VAULT")]
    vault: Option<PathBuf>,
}

impl VaultArg {
    fn resolve(&self) -> Result<PathBuf, Failure> {
        let here = std::env::current_dir()
            .map_err(|e| Failure::Usage(format!("Cannot read the current folder: {e}")))?;
        self.resolve_from(&here)
    }

    /// The vault to work on: the one named by `--vault` or `HELIXNOTES_VAULT`, else `here` if it
    /// is the root of a vault. Deliberately not the nearest folder above that is one: a sync
    /// uploads and deletes, so which folder it works on must never be a guess.
    fn resolve_from(&self, here: &Path) -> Result<PathBuf, Failure> {
        if let Some(vault) = &self.vault {
            return Ok(vault.clone());
        }
        if has_marker(here) {
            return Ok(here.to_path_buf());
        }
        Err(Failure::Usage(
            "No vault: pass --vault, set HELIXNOTES_VAULT, or run this from a vault's root folder (one with a .helixnotes folder; `helixnotes-cli init` makes one)".to_string(),
        ))
    }
}

/// What makes a folder a vault: the `.helixnotes` folder the app keeps there.
fn has_marker(folder: &Path) -> bool {
    helixnotes_dir(&folder.to_string_lossy()).is_dir()
}

#[derive(Subcommand)]
enum Command {
    /// Check the URL and login
    Test,
    /// Set up a vault here: write its .env, mark the folder as a vault, and test the connection
    Init {
        /// The folder to make a vault (created if missing)
        #[arg(long, default_value = ".")]
        vault: PathBuf,
        /// Read the password from standard input and keep it in the vault's .helixnotes folder
        /// (mode 600), instead of naming a --password-file
        #[arg(long, conflicts_with = "password_file")]
        password_stdin: bool,
        /// Replace the .env if there already is one
        #[arg(long)]
        force: bool,
    },
    /// Sync the vault folder with the server
    Sync {
        #[command(flatten)]
        vault: VaultArg,
        /// Make the folder a vault if it is not one yet, then sync (the first sync of a new vault)
        #[arg(long)]
        init: bool,
        /// Keep running and sync again after each interval
        #[arg(long)]
        watch: bool,
        /// Seconds between syncs with --watch
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(5..))]
        interval: u64,
        /// Go ahead even if the sync would delete a large share of the notes on either side (5 or
        /// more files and at least a fifth of them). Without it such a sync stops (exit code 4): a
        /// vault that lost its files must not wipe the server.
        #[arg(long)]
        allow_deletes: bool,
        /// Say what happens to every file while syncing
        #[arg(short, long)]
        verbose: bool,
        /// Do not draw the progress bar (it only shows on a terminal anyway)
        #[arg(long)]
        no_progress: bool,
    },
    /// Show when this vault last synced and whether a sync is running now
    Status {
        #[command(flatten)]
        vault: VaultArg,
    },
    /// List the conflict copies sync left in the vault
    Conflicts {
        #[command(flatten)]
        vault: VaultArg,
    },
    /// Forget what the last sync recorded: the next sync merges both sides and deletes nothing
    Forget {
        #[command(flatten)]
        vault: VaultArg,
    },
    /// Create an empty note and print its path
    New {
        #[command(flatten)]
        vault: VaultArg,
        /// The note's title; the file is named after it
        title: String,
        /// Folder inside the vault to put it in; created when missing
        #[arg(long)]
        notebook: Option<String>,
        /// Read the note's text from standard input
        #[arg(long)]
        stdin: bool,
    },
}

#[derive(Debug)]
enum Failure {
    /// The command was not given what it needs (no URL, no vault folder, an unreadable password
    /// file). Trying again changes nothing until the user does.
    Usage(String),
    /// Another sync holds this vault; trying again shortly is fine.
    Locked(String),
    /// The sync stopped on purpose, before changing anything, because it would have deleted most
    /// of the notes on one side.
    Protected(String),
    Other(String),
}

/// The empty-listing stop, for someone at a terminal: the engine's own text is written for the
/// desktop app and leaves no way forward.
const EMPTY_SERVER_HELP: &str = "Sync stopped to protect your notes: the server returned no files, but this vault has synced before, so nothing was deleted or changed.
Usual causes: the URL points at a different or empty folder (check HELIXNOTES_WEBDAV_URL), or the server's folder was cleared or restored.
If you cleared it on purpose and want to upload this vault again, run `helixnotes-cli forget`, then sync: the next sync merges both sides and deletes nothing.";

const CORRUPT_RECORD_HELP: &str = "The record of the last sync, .helixnotes/sync_state.json, cannot be read, so nothing was changed.
Run `helixnotes-cli forget` to drop it: the next sync merges both sides and deletes nothing.";

const VAULT_LOST_HELP: &str = "Usual causes: the vault folder was emptied or restored from an older copy, or --vault points at the wrong folder (`helixnotes-cli status` shows which one it is).
If you removed them on purpose, run `helixnotes-cli sync --allow-deletes`.";

const SERVER_LOST_HELP: &str = "Usual causes: the server's folder was cleared or restored from an older backup, or the URL points at a different folder (check HELIXNOTES_WEBDAV_URL).
If they were removed there on purpose, run `helixnotes-cli sync --allow-deletes`. To keep this vault's copy instead, run `helixnotes-cli forget`, then sync: the next sync merges both sides and deletes nothing.";

impl From<String> for Failure {
    fn from(message: String) -> Self {
        if message == EMPTY_LISTING_STOP {
            Failure::Protected(EMPTY_SERVER_HELP.to_string())
        } else if message.starts_with(INVALID_MANIFEST) {
            Failure::Protected(format!("{message}\n{CORRUPT_RECORD_HELP}"))
        } else if message.starts_with(PROTECTED_STOP) {
            let help = if message.contains("missing from this vault") {
                VAULT_LOST_HELP
            } else if message.contains("missing from the server") {
                SERVER_LOST_HELP
            } else {
                ""
            };
            // The engine ends with a generic "If you removed them on purpose, allow the
            // deletions."; the help below says how, so that sentence is dropped.
            let what_happened = match message.rfind(" If ") {
                Some(at) if message.ends_with("allow the deletions.") => &message[..at],
                _ => message.as_str(),
            };
            Failure::Protected(format!("{what_happened}\n{help}").trim_end().to_string())
        } else {
            Failure::Other(message)
        }
    }
}

impl Failure {
    fn message(&self) -> &str {
        match self {
            Failure::Usage(message)
            | Failure::Locked(message)
            | Failure::Protected(message)
            | Failure::Other(message) => message,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Failure::Usage(_) => "usage",
            Failure::Locked(_) => "locked",
            Failure::Protected(_) => "protected",
            Failure::Other(_) => "error",
        }
    }

    fn exit_code(&self) -> ExitCode {
        match self {
            Failure::Usage(_) => ExitCode::from(2),
            Failure::Locked(_) => ExitCode::from(3),
            Failure::Protected(_) => ExitCode::from(4),
            Failure::Other(_) => ExitCode::FAILURE,
        }
    }
}

/// The password file warning is given once, not at every cycle of `--watch`.
static PASSWORD_FILE_WARNED: AtomicBool = AtomicBool::new(false);

/// Set by the first SIGINT/SIGTERM: the sync in progress finishes, then the program stops.
static STOP: AtomicBool = AtomicBool::new(false);

fn main() -> ExitCode {
    restore_default_sigpipe();
    drop_empty_settings();
    // Before clap reads the environment: the file may hold the settings it needs.
    if let Err(error) = load_env_file(env_file_arg()) {
        eprintln!("Error: {error}");
        return ExitCode::from(2);
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // Help and version go to the terminal as usual; a real usage error is JSON when asked.
        Err(error) if error.use_stderr() && std::env::args_os().any(|arg| arg == "--json") => {
            println!("{}", usage_json(&error.to_string()));
            return ExitCode::from(2);
        }
        Err(error) => error.exit(),
    };
    // Same TLS setup as the app; the HTTP client needs a provider installed first.
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("Failed to install rustls crypto provider");

    let json = cli.json;
    let result = run(cli);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            report(json, &failure);
            failure.exit_code()
        }
    }
}

/// Rust ignores SIGPIPE, so printing into a pipe whose reader has gone (`helixnotes-cli status |
/// head -1`) panics. A command line tool should just stop quietly, as the shell expects.
fn restore_default_sigpipe() {
    #[cfg(unix)]
    {
        // SAFETY: setting a signal's disposition to the default, once, before any other thread
        // exists.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        }
    }
}

/// Runs the command that was asked for.
fn run(cli: Cli) -> Result<(), Failure> {
    let json = cli.json;
    match cli.command {
        Command::Test => test(&cli.server, json),
        Command::Init {
            vault,
            password_stdin,
            force,
        } => init(&cli.server, &vault, password_stdin, force, json),
        Command::Sync {
            vault,
            init,
            watch,
            interval,
            allow_deletes,
            verbose,
            no_progress,
        } => run_sync(
            &cli.server,
            &vault.resolve()?,
            &SyncOptions {
                watch_interval: watch.then_some(interval),
                json,
                progress: !no_progress,
                verbose,
                allow_deletes,
                init,
            },
        ),
        Command::Forget { vault } => forget(&vault.resolve()?, json),
        Command::Status { vault } => show_status(&vault.resolve()?, json),
        Command::Conflicts { vault } => list_conflicts(&vault.resolve()?, json),
        Command::New {
            vault,
            title,
            notebook,
            stdin,
        } => new_note(&vault.resolve()?, &title, notebook.as_deref(), stdin, json),
    }
}

/// A `HELIXNOTES_*` variable that is set but empty (`HELIXNOTES_LIST_PARALLEL=`, a template line)
/// means "not set", not a value to reject.
fn drop_empty_settings() {
    let empty: Vec<_> = std::env::vars_os()
        .filter(|(key, value)| value.is_empty() && key.to_string_lossy().starts_with("HELIXNOTES_"))
        .map(|(key, _)| key)
        .collect();
    for key in empty {
        std::env::remove_var(key);
    }
}

/// The `--env-file` value, found by hand because it has to be known before clap runs.
fn env_file_arg() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--env-file" {
            return args.next().map(PathBuf::from);
        }
        if let Some(path) = arg.to_str().and_then(|a| a.strip_prefix("--env-file=")) {
            return Some(PathBuf::from(path));
        }
    }
    None
}

/// Loads `HELIXNOTES_*` settings from the given file, or from `./.env` when there is one. A
/// setting already in the environment wins, and other keys in the file are ignored so a shared
/// `.env` cannot change anything but this tool.
fn load_env_file(explicit: Option<PathBuf>) -> Result<(), String> {
    let implicit = explicit.is_none();
    let path = explicit.unwrap_or_else(|| PathBuf::from(".env"));
    let Some(text) = read_env_text(&path, implicit)? else {
        return Ok(());
    };
    for (key, value) in parse_env(&text) {
        if !value.is_empty() && std::env::var_os(&key).is_none() {
            std::env::set_var(key, value);
        }
    }
    Ok(())
}

/// The text of the env file. One that was named must be readable. The `./.env` that is looked
/// for by itself may be missing, and an unrelated one that cannot be read is left out with a
/// warning rather than stopping a command that never asked for it.
fn read_env_text(path: &Path, implicit: bool) -> Result<Option<String>, String> {
    if implicit && !path.is_file() {
        return Ok(None);
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if implicit => {
            eprintln!("Warning: ignoring {}: {e}", path.display());
            Ok(None)
        }
        Err(e) => Err(format!("Cannot read env file {}: {e}", path.display())),
    }
}

/// `KEY=value` lines. Blank lines and `#` comments are skipped, `export ` is allowed, and a value
/// may be wrapped in single or double quotes. There is no `$VAR` expansion: use full paths.
fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut settings = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !key.starts_with("HELIXNOTES_") || line.starts_with('#') {
            continue;
        }
        let value = value.trim();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..]
                .split_once(quote)
                .map_or(&value[1..], |(inside, _)| inside),
            _ => value.split(" #").next().unwrap_or(value).trim_end(),
        };
        settings.push((key.to_string(), value.to_string()));
    }
    settings
}

/// A usage error as the JSON the rest of the tool prints: clap's message up to its usage lines.
fn usage_json(message: &str) -> serde_json::Value {
    let reason = message.split("\n\n").next().unwrap_or(message).trim();
    let reason = reason.strip_prefix("error: ").unwrap_or(reason);
    serde_json::json!({ "ok": false, "ts": now(), "code": "usage", "error": reason })
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn report(json: bool, failure: &Failure) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": false,
                "ts": now(),
                "code": failure.code(),
                "error": failure.message(),
            })
        );
    } else {
        eprintln!("Error: {}", failure.message());
    }
}

fn config(server: &Server) -> Result<WebdavConfig, Failure> {
    let url = server.url.clone().unwrap_or_default();
    if url.trim().is_empty() {
        return Err(Failure::Usage(
            "No WebDAV URL: pass --url or set HELIXNOTES_WEBDAV_URL".to_string(),
        ));
    }
    let password = match &server.password_file {
        Some(path) => read_password_file(path).map_err(Failure::Usage)?,
        None => std::env::var(PASSWORD_ENV).unwrap_or_default(),
    };
    Ok(WebdavConfig {
        url,
        username: server.username.clone().unwrap_or_default(),
        password,
        // 0 is the engine's default.
        listing_parallelism: server.list_parallel.unwrap_or(0) as usize,
    })
}

fn read_password_file(path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Cannot read password file {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(path) {
            if metadata.permissions().mode() & 0o077 != 0
                && !PASSWORD_FILE_WARNED.swap(true, Ordering::SeqCst)
            {
                eprintln!(
                    "Warning: password file {} can be read by other users; run chmod 600 on it",
                    path.display()
                );
            }
        }
    }
    let password = raw.trim_end_matches(['\n', '\r']);
    if password.is_empty() {
        return Err(format!("Password file {} is empty", path.display()));
    }
    Ok(password.to_string())
}

fn existing_vault(vault: &Path) -> Result<&str, Failure> {
    if !vault.is_dir() {
        let hint = if vault.starts_with("~") {
            " (a `~` is only expanded by the shell, not in a .env file or a quoted value: write the full path)"
        } else {
            ""
        };
        return Err(Failure::Usage(format!(
            "Vault folder not found: {}{hint}",
            vault.display()
        )));
    }
    vault
        .to_str()
        .ok_or_else(|| Failure::Usage("The vault path must be valid UTF-8".to_string()))
}

// ───────────────────────── init ─────────────────────────

/// Where `init` put things.
struct Initialised {
    vault: PathBuf,
    env_file: PathBuf,
    password_file: Option<PathBuf>,
}

/// Writes a file only its owner can read.
fn write_private(path: &Path, text: &str) -> Result<(), Failure> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| Failure::Other(format!("Cannot write {}: {e}", path.display())))
}

/// The password from the first line of `input`, without its line ending.
fn read_password(mut input: impl std::io::Read) -> Result<String, Failure> {
    let mut text = String::new();
    input.read_to_string(&mut text).map_err(|e| {
        Failure::Usage(format!("Cannot read the password from standard input: {e}"))
    })?;
    let password = text.lines().next().unwrap_or("").trim_end_matches('\r');
    if password.is_empty() {
        return Err(Failure::Usage("No password on standard input".to_string()));
    }
    Ok(password.to_string())
}

/// Makes `vault` a vault and writes its settings, without touching the network.
fn write_vault(
    server: &Server,
    vault: &Path,
    password: Option<String>,
    force: bool,
) -> Result<Initialised, Failure> {
    let url = server.url.clone().unwrap_or_default();
    if url.trim().is_empty() {
        return Err(Failure::Usage(
            "No WebDAV URL: pass --url or set HELIXNOTES_WEBDAV_URL".to_string(),
        ));
    }
    fs::create_dir_all(vault)
        .map_err(|e| Failure::Other(format!("Cannot create {}: {e}", vault.display())))?;
    let vault = fs::canonicalize(vault)
        .map_err(|e| Failure::Other(format!("Cannot open {}: {e}", vault.display())))?;
    let env_file = vault.join(".env");
    if env_file.exists() && !force {
        return Err(Failure::Usage(format!(
            "{} already exists. Edit it, or pass --force to replace it.",
            env_file.display()
        )));
    }
    let marker = helixnotes_dir(&vault.to_string_lossy());
    fs::create_dir_all(&marker)
        .map_err(|e| Failure::Other(format!("Cannot create {}: {e}", marker.display())))?;

    let password_file = match (&password, &server.password_file) {
        (Some(password), _) => {
            let path = marker.join("password");
            write_private(&path, &format!("{password}\n"))?;
            Some(path)
        }
        (None, Some(path)) => Some(
            std::path::absolute(path)
                .map_err(|e| Failure::Usage(format!("Cannot resolve {}: {e}", path.display())))?,
        ),
        (None, None) => None,
    };

    // A .env has no escapes, so a value with a quote in it cannot be written faithfully.
    let line = |key: &str, value: &str| -> Result<String, Failure> {
        if value.contains('"') || value.contains('\n') {
            return Err(Failure::Usage(format!(
                "{key} cannot contain a quote or a newline"
            )));
        }
        Ok(format!("{key}=\"{value}\"\n"))
    };
    let mut text =
        String::from("# Settings for helixnotes-cli, read when it runs from this folder.\n");
    text += &line("HELIXNOTES_WEBDAV_URL", url.trim())?;
    if let Some(username) = server.username.as_deref().filter(|u| !u.is_empty()) {
        text += &line("HELIXNOTES_WEBDAV_USERNAME", username)?;
    }
    if let Some(path) = &password_file {
        text += &line("HELIXNOTES_WEBDAV_PASSWORD_FILE", &path.to_string_lossy())?;
    }
    text += &line("HELIXNOTES_VAULT", &vault.to_string_lossy())?;
    if let Some(n) = server.list_parallel {
        text += &line("HELIXNOTES_LIST_PARALLEL", &n.to_string())?;
    }
    write_private(&env_file, &text)?;
    Ok(Initialised {
        vault,
        env_file,
        password_file,
    })
}

fn init(
    server: &Server,
    vault: &Path,
    password_stdin: bool,
    force: bool,
    json: bool,
) -> Result<(), Failure> {
    let password = if password_stdin {
        Some(read_password(std::io::stdin())?)
    } else {
        None
    };
    let made = write_vault(server, vault, password, force)?;
    if made.password_file.is_none() {
        // The test below may still pass on a password in this shell's environment, which a
        // `sync` run later, from cron say, will not have.
        eprintln!(
            "Warning: no password was saved. Pass --password-stdin or --password-file, or `sync` will need HELIXNOTES_WEBDAV_PASSWORD each time."
        );
    }

    // The settings are saved either way; the test says whether they work.
    let mut settings = server_from_file(&made);
    settings.url = server.url.clone();
    settings.username = server.username.clone();
    settings.list_parallel = server.list_parallel;
    let tested = config(&settings)
        .map_err(|f| f.message().to_string())
        .and_then(test_connection);
    // A failed test is the command's failure: `main` reports it, once, and sets the exit code.
    let message = tested.map_err(|error| {
        Failure::Other(format!(
            "The connection test failed: {error}\nThe settings are saved in {}.",
            made.env_file.display()
        ))
    })?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "ts": now(),
                "vault": made.vault,
                "env_file": made.env_file,
                "password_file": made.password_file,
                "connection": message,
            })
        );
    } else {
        println!("Vault ready: {}", made.vault.display());
        println!("Settings written to {}", made.env_file.display());
        println!("{message}.");
        println!("Next: cd {} && helixnotes-cli sync", made.vault.display());
    }
    Ok(())
}

/// The password file `init` wrote or was given, as server settings for the connection test.
fn server_from_file(made: &Initialised) -> Server {
    Server {
        url: None,
        username: None,
        password_file: made.password_file.clone(),
        list_parallel: None,
    }
}

fn test(server: &Server, json: bool) -> Result<(), Failure> {
    let message = test_connection(config(server)?)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "ok": true, "ts": now(), "message": message })
        );
    } else {
        println!("{message}");
    }
    Ok(())
}

struct SyncOptions {
    watch_interval: Option<u64>,
    json: bool,
    /// Draw the live display (still only on a terminal).
    progress: bool,
    verbose: bool,
    /// Do not refuse a sync that would delete most of the notes.
    allow_deletes: bool,
    /// Make the folder a vault first if it is not one.
    init: bool,
}

fn run_sync(server: &Server, vault: &Path, options: &SyncOptions) -> Result<(), Failure> {
    config(server)?;
    let vault_str = existing_vault(vault)?;
    require_vault(vault, options.init)?;
    let _lock = lock_vault(vault)?;
    // Without this a SIGTERM would kill the process in the middle of a sync.
    let _ = ctrlc::set_handler(|| {
        if STOP.swap(true, Ordering::SeqCst) {
            std::process::exit(130);
        }
    });

    loop {
        match sync_once(server, vault, vault_str, options) {
            Err(error) if options.watch_interval.is_none() => return Err(error),
            // A watching sync stays up through a server outage and retries next time.
            Err(error) => report(options.json, &error),
            Ok(()) => {}
        }
        let Some(seconds) = options.watch_interval else {
            return Ok(());
        };
        if !wait(seconds) {
            return Ok(());
        }
    }
}

/// Sleeps `seconds`, or less once a stop is requested. False means stop.
fn wait(seconds: u64) -> bool {
    for _ in 0..seconds {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    !STOP.load(Ordering::SeqCst)
}

/// A sync only runs in a vault. A folder with no `.helixnotes` is most often a drive that is not
/// mounted, an empty mount point, or the wrong folder, and syncing it would download the whole
/// server into it. `init` is the way to say it is on purpose.
fn require_vault(vault: &Path, init: bool) -> Result<(), Failure> {
    if has_marker(vault) {
        return Ok(());
    }
    if init {
        let folder = helixnotes_dir(&vault.to_string_lossy());
        return fs::create_dir_all(&folder)
            .map_err(|e| Failure::Other(format!("Cannot create {}: {e}", folder.display())));
    }
    Err(Failure::Usage(format!(
        "{} is not a vault yet: it has no .helixnotes folder.
Run `helixnotes-cli init` there, or add --init to make it one with this sync.
If it should already hold your notes, check that the drive is mounted and that --vault is the right folder.",
        vault.display()
    )))
}

fn lock_path(vault: &Path) -> PathBuf {
    helixnotes_dir(&vault.to_string_lossy()).join("cli.lock")
}

/// Only one sync may run on a vault at a time; a second `helixnotes-cli` (a cron job during
/// `--watch`, say) stops here instead of racing the first.
fn lock_vault(vault: &Path) -> Result<Option<fs::File>, Failure> {
    // No `.helixnotes`, no sync can be running, and a lock must not make the folder a vault.
    if !has_marker(vault) {
        return Ok(None);
    }
    let path = lock_path(vault);
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    file.try_lock_exclusive().map_err(|e| {
        if lock_is_held_by_another(&e) {
            Failure::Locked("Another helixnotes-cli is already syncing this vault".to_string())
        } else {
            // Some file systems (network and FUSE mounts) cannot lock at all: say so, instead of
            // calling it "busy" and having a scheduler retry for ever.
            Failure::Other(format!("Cannot lock {}: {e}", path.display()))
        }
    })?;
    Ok(Some(file))
}

/// Whether a failed lock attempt means another process holds it, rather than a file system
/// that cannot lock.
fn lock_is_held_by_another(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::WouldBlock
        || error.raw_os_error() == fs4::lock_contended_error().raw_os_error()
}

fn is_syncing(vault: &Path) -> bool {
    // Closing the file again releases the lock if this call took it.
    fs::File::open(lock_path(vault)).is_ok_and(|file| {
        file.try_lock_exclusive()
            .is_err_and(|e| lock_is_held_by_another(&e))
    })
}

fn sync_once(
    server: &Server,
    vault: &Path,
    vault_str: &str,
    options: &SyncOptions,
) -> Result<(), Failure> {
    let json = options.json;
    let reporter = Reporter::new(options.progress, options.verbose);
    let started = Instant::now();
    let findings = RefCell::new(Vec::new());
    let outcome = sync_inner(
        server,
        vault_str,
        &reporter,
        !options.allow_deletes,
        &findings,
    );
    let findings = findings.into_inner();
    reporter.finish();
    let elapsed = started.elapsed();
    if let Err(error) = record_status(vault, outcome.as_ref().map(|(summary, _)| summary)) {
        eprintln!("Warning: {error}");
    }
    let (summary, changed) = outcome?;

    if json {
        let changed: Vec<_> = changed
            .iter()
            .map(|(path, event)| {
                serde_json::json!({ "path": path, "event": report::event_name(event) })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "ts": now(),
                "duration_ms": elapsed.as_millis() as u64,
                "summary": summary,
                "changed": changed,
                "front_matter": report::front_matter_json(&findings),
            })
        );
    } else {
        let mut lines = report::front_matter_lines(&findings);
        lines.extend(report::lines(&changed, options.verbose));
        // A watching sync that found nothing to do says nothing, instead of a line every cycle.
        let idle = options.watch_interval.is_some() && is_idle(&summary) && lines.is_empty();
        if !idle {
            println!("{}", describe(&summary, elapsed));
            for line in lines {
                println!("{line}");
            }
        }
    }
    Ok(())
}

fn is_idle(summary: &SyncSummary) -> bool {
    summary.uploaded
        + summary.downloaded
        + summary.deleted_local
        + summary.deleted_remote
        + summary.conflicts
        == 0
}

type Changed = Vec<(String, &'static str)>;

fn sync_inner(
    server: &Server,
    vault: &str,
    reporter: &Reporter,
    guard_deletions: bool,
    findings: &RefCell<Vec<normalize::Finding>>,
) -> Result<(SyncSummary, Changed), Failure> {
    // This process is the only writer of the vault while it syncs, so these never contend.
    let note_save = tokio::sync::Mutex::new(());
    let importing = AtomicBool::new(false);
    let host = SyncHost {
        note_save: &note_save,
        importing: &importing,
        progress: &|phase| reporter.phase(phase),
    };
    let mut changed = Vec::new();
    let summary = sync_vault_with_events(
        vault,
        config(server)?,
        &host,
        &|event| reporter.event(event),
        guard_deletions.then(DeletionGuard::default),
        // What the app does when it saves a note, for the notes edited here since the last
        // sync; it needs to know what the server holds, so it waits for the listing.
        Some(&|identity, remote| {
            reporter.phase("checking");
            match normalize::fix(vault, identity, remote) {
                Ok(fixed) => *findings.borrow_mut() = fixed,
                // The sync reports an unreadable record itself, with the way out.
                Err(error) if error.starts_with(INVALID_MANIFEST) => {}
                Err(error) => {
                    eprintln!("Warning: could not update the notes' front matter: {error}")
                }
            }
        }),
        |changes| {
            changed = changes
                .into_iter()
                .map(|(path, event)| (relative(&path, vault), event))
                .collect();
            changed.sort();
        },
    )
    .map_err(Failure::from)?;
    Ok((summary, changed))
}

fn relative(path: &Path, vault: &str) -> String {
    path.strip_prefix(vault)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn describe(summary: &SyncSummary, elapsed: Duration) -> String {
    format!(
        "Synced in {:.1}s: {} uploaded, {} downloaded, {} deleted here, {} deleted on the server, {} conflicts",
        elapsed.as_secs_f64(),
        summary.uploaded,
        summary.downloaded,
        summary.deleted_local,
        summary.deleted_remote,
        summary.conflicts
    )
}

// ───────────────────────── status ─────────────────────────

/// What the last runs did, kept in `.helixnotes/cli_status.json` (never synced).
#[derive(Default, Serialize, Deserialize)]
struct Status {
    last_attempt: Option<String>,
    last_success: Option<String>,
    /// The error of the last attempt, as `sync` printed it; empty when it worked.
    last_error: Option<String>,
    /// What kind of error it was: `error`, `usage`, `locked` or `protected`.
    #[serde(default)]
    last_error_code: Option<String>,
    last_summary: Option<serde_json::Value>,
}

fn status_path(vault: &Path) -> PathBuf {
    helixnotes_dir(&vault.to_string_lossy()).join("cli_status.json")
}

fn read_status(vault: &Path) -> Status {
    fs::read(status_path(vault))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn record_status(vault: &Path, result: Result<&SyncSummary, &Failure>) -> Result<(), String> {
    let mut status = read_status(vault);
    let at = now();
    status.last_attempt = Some(at.clone());
    match result {
        Ok(summary) => {
            status.last_success = Some(at);
            status.last_error = None;
            status.last_error_code = None;
            status.last_summary = serde_json::to_value(summary).ok();
        }
        Err(failure) => {
            status.last_error = Some(failure.message().to_string());
            status.last_error_code = Some(failure.code().to_string());
        }
    }
    let bytes = serde_json::to_vec_pretty(&status).map_err(|e| e.to_string())?;
    let path = status_path(vault);
    fs::create_dir_all(path.parent().expect("the status file is inside a folder"))
        .and_then(|()| replace_file_atomically(&path, &bytes).map_err(std::io::Error::other))
        .map_err(|e| format!("Cannot save sync status: {e}"))
}

fn show_status(vault: &Path, json: bool) -> Result<(), Failure> {
    existing_vault(vault)?;
    let status = read_status(vault);
    let running = is_syncing(vault);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "ts": now(),
                "vault": vault,
                "running": running,
                "status": status,
            })
        );
        return Ok(());
    }
    println!("Vault: {}", vault.display());
    match (&status.last_success, &status.last_attempt) {
        (Some(success), _) => println!("Last successful sync: {success}"),
        (None, Some(_)) => println!("Last successful sync: never"),
        (None, None) => println!("Never synced by helixnotes-cli"),
    }
    if let Some(summary) = &status.last_summary {
        println!("  {summary}");
    }
    if let Some(error) = &status.last_error {
        println!(
            "Last attempt failed ({}): {error}",
            status.last_attempt.as_deref().unwrap_or("unknown time")
        );
    }
    if running {
        println!("A sync is running now.");
    }
    Ok(())
}

// ───────────────────────── conflicts ─────────────────────────

fn list_conflicts(vault: &Path, json: bool) -> Result<(), Failure> {
    let found = find_conflict_copies(existing_vault(vault)?)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "ok": true, "ts": now(), "conflicts": found })
        );
    } else if found.is_empty() {
        println!("No conflict copies.");
    } else {
        for path in &found {
            println!("{path}");
        }
    }
    Ok(())
}

// ───────────────────────── forget ─────────────────────────

fn forget(vault: &Path, json: bool) -> Result<(), Failure> {
    let vault_str = existing_vault(vault)?;
    // Not while a sync is using the record.
    let _lock = lock_vault(vault)?;
    forget_baseline(vault_str)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "ok": true, "ts": now(), "forgotten": true })
        );
    } else {
        println!(
            "Forgot what the last sync recorded for {}.\nThe next sync merges both sides and deletes nothing; a note that differs on both sides is kept as a conflict copy.",
            vault.display()
        );
    }
    Ok(())
}

// ───────────────────────── new ─────────────────────────

fn new_note(
    vault: &Path,
    title: &str,
    notebook: Option<&str>,
    stdin: bool,
    json: bool,
) -> Result<(), Failure> {
    existing_vault(vault)?;
    let mut body = String::new();
    if stdin {
        std::io::stdin()
            .read_to_string(&mut body)
            .map_err(|e| format!("Cannot read the note text from standard input: {e}"))?;
    }
    let note = note::create_note(vault, notebook, title, &body)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "ts": now(),
                "path": note.path,
                "relative_path": note.relative_path,
                "id": note.id,
                "title": note.title,
            })
        );
    } else {
        println!("{}", note.path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn server(url: Option<&str>, password_file: Option<PathBuf>) -> Server {
        Server {
            url: url.map(str::to_string),
            username: None,
            password_file,
            list_parallel: None,
        }
    }

    #[test]
    fn env_files_hold_quoted_and_plain_settings_for_this_tool_only() {
        let parsed = parse_env(
            "# comment\n\nHELIXNOTES_WEBDAV_URL=\"https://x.test/dav\"\n\
             export HELIXNOTES_WEBDAV_USERNAME='me'  \n\
             HELIXNOTES_VAULT=/home/me/notes # where\n\
             HELIXNOTES_WEBDAV_PASSWORD=\"pa ss#word\" # kept whole\n\
             #HELIXNOTES_COMMENTED=1\n\
             PATH=/evil\n\
             HELIXNOTES_EMPTY=\n\
             not a setting\n",
        );
        let get = |key: &str| {
            parsed
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("HELIXNOTES_WEBDAV_URL"), Some("https://x.test/dav"));
        assert_eq!(get("HELIXNOTES_WEBDAV_USERNAME"), Some("me"));
        assert_eq!(get("HELIXNOTES_VAULT"), Some("/home/me/notes"));
        assert_eq!(get("HELIXNOTES_WEBDAV_PASSWORD"), Some("pa ss#word"));
        assert_eq!(get("HELIXNOTES_EMPTY"), Some(""));
        assert_eq!(get("HELIXNOTES_COMMENTED"), None);
        assert_eq!(get("PATH"), None);
        assert_eq!(parsed.len(), 5);
    }

    #[test]
    fn a_named_env_file_must_exist() {
        let error = load_env_file(Some(PathBuf::from("/nonexistent/helixnotes.env")));
        assert!(error.unwrap_err().contains("Cannot read env file"));
    }

    #[test]
    fn listing_parallelism_is_unset_by_default_and_stays_within_bounds() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                ["helixnotes-cli", "sync", "--vault", "/v"]
                    .iter()
                    .chain(args),
            )
        };
        let parallel = |cli: Cli| cli.server.list_parallel;
        assert_eq!(parallel(parse(&[]).ok().unwrap()), None);
        assert_eq!(
            parallel(parse(&["--list-parallel", "1"]).ok().unwrap()),
            Some(1)
        );
        assert_eq!(
            parallel(parse(&["--list-parallel", "16"]).ok().unwrap()),
            Some(16)
        );
        for bad in ["0", "17", "-1", "many"] {
            assert!(parse(&["--list-parallel", bad]).is_err(), "{bad}");
        }
        // It also works on commands that only talk to the server.
        assert!(Cli::try_parse_from(["helixnotes-cli", "--list-parallel", "3", "test"]).is_ok());
    }

    fn protective(message: &str) -> String {
        match Failure::from(message.to_string()) {
            Failure::Protected(text) => text,
            _ => panic!("expected a protective stop for {message:?}"),
        }
    }

    #[test]
    fn each_protective_stop_says_what_to_check_and_the_way_out() {
        // The vault lost its files: a flag exists, and the usual causes are named.
        let vault_lost = protective(&format!(
            "{PROTECTED_STOP}: it would delete 20 of the 20 files it keeps in step from the \
             server, because they are missing from this vault (for example a.md). If you \
             removed them on purpose, allow the deletions."
        ));
        assert!(vault_lost.contains("wrong folder"), "{vault_lost}");
        assert!(
            !vault_lost.contains("mounted"),
            "an unmounted drive cannot trigger this stop: {vault_lost}"
        );
        assert!(vault_lost.contains("--allow-deletes"), "{vault_lost}");
        assert!(vault_lost.contains("for example a.md"), "{vault_lost}");
        assert_eq!(vault_lost.matches("on purpose").count(), 1, "{vault_lost}");

        // The server lost its files: the flag, or keep this vault's copy with `forget`.
        let server_lost = protective(&format!(
            "{PROTECTED_STOP}: it would delete 20 of the 20 files in this vault, because they \
             are missing from the server (for example a.md). If they were removed there on \
             purpose, allow the deletions."
        ));
        assert!(server_lost.contains("--allow-deletes"), "{server_lost}");
        assert!(
            server_lost.contains("helixnotes-cli forget"),
            "{server_lost}"
        );

        // An empty server: no flag helps, so the way out is `forget`, and it says so.
        let empty = protective(EMPTY_LISTING_STOP);
        assert!(empty.contains("helixnotes-cli forget"), "{empty}");
        assert!(!empty.contains("--allow-deletes"), "{empty}");
        assert!(
            !empty.contains("the app"),
            "it is written for a terminal: {empty}"
        );

        assert!(matches!(
            Failure::from("Authentication failed".to_string()),
            Failure::Other(_)
        ));
    }

    #[test]
    fn forgetting_removes_only_the_sync_record_and_is_fine_to_repeat() {
        let vault = tempfile::tempdir().unwrap();
        let note = vault.path().join("a.md");
        fs::write(&note, "kept").unwrap();
        fs::create_dir_all(vault.path().join(".helixnotes")).unwrap();
        let record = vault.path().join(".helixnotes/sync_state.json");
        fs::write(&record, r#"{"identity":"x","files":{}}"#).unwrap();

        assert!(forget(vault.path(), true).is_ok());
        assert!(!record.exists());
        assert_eq!(fs::read_to_string(&note).unwrap(), "kept");
        assert!(
            forget(vault.path(), true).is_ok(),
            "nothing to forget is fine"
        );
        assert!(forget(&vault.path().join("missing"), true).is_err());
    }

    #[test]
    fn deletions_are_guarded_unless_the_flag_says_otherwise() {
        let allowed = |args: &[&str]| match Cli::try_parse_from(
            ["helixnotes-cli", "sync", "--vault", "/v"]
                .iter()
                .chain(args),
        )
        .ok()
        .unwrap()
        .command
        {
            Command::Sync { allow_deletes, .. } => allow_deletes,
            _ => unreachable!(),
        };
        assert!(!allowed(&[]));
        assert!(allowed(&["--allow-deletes"]));
    }

    #[test]
    fn a_watching_sync_is_quiet_only_when_nothing_happened() {
        assert!(is_idle(&SyncSummary::default()));
        for busy in [
            SyncSummary {
                uploaded: 1,
                ..Default::default()
            },
            SyncSummary {
                downloaded: 1,
                ..Default::default()
            },
            SyncSummary {
                deleted_local: 1,
                ..Default::default()
            },
            SyncSummary {
                deleted_remote: 1,
                ..Default::default()
            },
            SyncSummary {
                conflicts: 1,
                ..Default::default()
            },
        ] {
            assert!(!is_idle(&busy));
        }
    }

    #[test]
    fn a_tilde_in_the_vault_path_gets_a_hint() {
        let error = existing_vault(Path::new("~/notes")).unwrap_err();
        assert!(
            error.message().contains("write the full path"),
            "{}",
            error.message()
        );
        let error = existing_vault(Path::new("/nonexistent/notes")).unwrap_err();
        assert!(
            !error.message().contains("write the full path"),
            "{}",
            error.message()
        );
        // A configuration mistake is a usage error: exit 2, never retried as an outage.
        assert!(matches!(error, Failure::Usage(_)));
    }

    #[test]
    fn an_unreadable_sync_record_points_to_forget_and_is_a_protective_stop() {
        let message =
            format!("{INVALID_MANIFEST}; sync stopped to protect your notes: key must be a string");
        match Failure::from(message) {
            Failure::Protected(text) => {
                assert!(text.contains("helixnotes-cli forget"), "{text}");
                assert!(text.contains("sync_state.json"), "{text}");
            }
            _ => panic!("an unreadable record must be a protective stop"),
        }
    }

    #[test]
    fn a_usage_error_is_json_when_json_was_asked_for() {
        let error =
            Cli::try_parse_from(["helixnotes-cli", "--json", "sync", "--list-parallel", "99"])
                .err()
                .unwrap();
        let json = usage_json(&error.to_string());
        assert_eq!(json["ok"], false);
        assert_eq!(json["code"], "usage");
        let reason = json["error"].as_str().unwrap();
        assert!(reason.contains("--list-parallel"), "{reason}");
        assert!(
            !reason.contains("Usage:"),
            "only the reason, not the usage lines: {reason}"
        );
        // Help is not an error.
        assert!(!Cli::try_parse_from(["helixnotes-cli", "--help"])
            .err()
            .unwrap()
            .use_stderr());
    }

    #[test]
    fn an_env_file_that_was_not_asked_for_may_be_missing_or_unreadable_but_a_named_one_may_not() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join(".env");
        assert_eq!(read_env_text(&missing, true), Ok(None));
        assert!(read_env_text(&missing, false).is_err());
        // Something that cannot be read as text (here a folder named .env): left out, not fatal.
        let unreadable = dir.path().join("folder");
        fs::create_dir(&unreadable).unwrap();
        assert_eq!(read_env_text(&unreadable, true), Ok(None));
        assert!(read_env_text(&unreadable, false).is_err());
        fs::write(&missing, "HELIXNOTES_VAULT=/v\n").unwrap();
        assert_eq!(
            read_env_text(&missing, true).unwrap().as_deref(),
            Some("HELIXNOTES_VAULT=/v\n")
        );
    }

    fn vault_arg(path: Option<&str>) -> VaultArg {
        VaultArg {
            vault: path.map(PathBuf::from),
        }
    }

    #[test]
    fn the_vault_is_the_named_one_or_the_current_folder_if_that_is_a_vault_root() {
        let root = tempfile::tempdir().unwrap();
        // A named vault is used as it is, wherever we stand.
        assert_eq!(
            vault_arg(Some("/some/vault"))
                .resolve_from(root.path())
                .unwrap(),
            PathBuf::from("/some/vault")
        );
        // No name and no marker: an error that says what to do, never a guess.
        let error = vault_arg(None).resolve_from(root.path()).unwrap_err();
        assert!(matches!(error, Failure::Usage(_)));
        assert!(error.message().contains("--vault"), "{}", error.message());
        // With the marker, the folder itself.
        fs::create_dir(root.path().join(".helixnotes")).unwrap();
        assert_eq!(
            vault_arg(None).resolve_from(root.path()).unwrap(),
            root.path()
        );
    }

    #[test]
    fn a_folder_inside_a_vault_is_not_taken_for_it() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join(".helixnotes")).unwrap();
        let inside = root.path().join("Work");
        fs::create_dir(&inside).unwrap();
        assert!(vault_arg(None).resolve_from(&inside).is_err());
    }

    #[test]
    fn a_sync_needs_a_vault_unless_told_to_make_one() {
        let folder = tempfile::tempdir().unwrap();
        let error = require_vault(folder.path(), false).unwrap_err();
        assert!(matches!(error, Failure::Usage(_)));
        assert!(
            error.message().contains("helixnotes-cli init"),
            "{}",
            error.message()
        );
        assert!(error.message().contains("mounted"), "{}", error.message());
        assert!(
            !folder.path().join(".helixnotes").exists(),
            "refusing must not make it a vault"
        );

        require_vault(folder.path(), true).unwrap();
        assert!(folder.path().join(".helixnotes").is_dir());
        require_vault(folder.path(), false).unwrap();
    }

    #[test]
    fn locking_a_folder_that_is_not_a_vault_does_not_make_it_one() {
        let folder = tempfile::tempdir().unwrap();
        assert!(lock_vault(folder.path()).unwrap().is_none());
        assert!(!folder.path().join(".helixnotes").exists());
    }

    fn server_with(url: &str) -> Server {
        Server {
            url: Some(url.to_string()),
            username: Some("notes".to_string()),
            password_file: None,
            list_parallel: None,
        }
    }

    #[test]
    fn init_makes_a_vault_with_private_settings_and_a_password_that_is_not_in_them() {
        let parent = tempfile::tempdir().unwrap();
        let vault = parent.path().join("notes");
        let made = write_vault(
            &server_with("http://127.0.0.1:8080"),
            &vault,
            Some("s3cret".to_string()),
            false,
        )
        .unwrap();

        assert!(made.vault.join(".helixnotes").is_dir());
        let env = fs::read_to_string(&made.env_file).unwrap();
        assert!(
            env.contains("HELIXNOTES_WEBDAV_URL=\"http://127.0.0.1:8080\""),
            "{env}"
        );
        assert!(
            env.contains("HELIXNOTES_WEBDAV_USERNAME=\"notes\""),
            "{env}"
        );
        assert!(
            env.contains(&format!("HELIXNOTES_VAULT=\"{}\"", made.vault.display())),
            "{env}"
        );
        assert!(
            !env.contains("s3cret"),
            "the password stays out of the .env: {env}"
        );
        let password_file = made.password_file.unwrap();
        assert_eq!(fs::read_to_string(&password_file).unwrap(), "s3cret\n");
        assert!(password_file.starts_with(made.vault.join(".helixnotes")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&password_file, &made.env_file] {
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        // What it wrote is what the tool reads back.
        let parsed = parse_env(&env);
        assert!(parsed
            .iter()
            .any(|(k, v)| k == "HELIXNOTES_WEBDAV_PASSWORD_FILE"
                && v == &password_file.to_string_lossy()));
    }

    #[test]
    fn init_never_overwrites_settings_unless_forced_and_refuses_what_a_env_cannot_hold() {
        let vault = tempfile::tempdir().unwrap();
        let server = server_with("http://x.test");
        write_vault(&server, vault.path(), None, false).unwrap();
        fs::write(vault.path().join(".env"), "mine").unwrap();
        let error = write_vault(&server, vault.path(), None, false)
            .err()
            .unwrap();
        assert!(matches!(error, Failure::Usage(_)));
        assert_eq!(
            fs::read_to_string(vault.path().join(".env")).unwrap(),
            "mine"
        );
        write_vault(&server, vault.path(), None, true).unwrap();
        assert!(fs::read_to_string(vault.path().join(".env"))
            .unwrap()
            .contains("http://x.test"));

        assert!(write_vault(
            &server_with("http://x.test/\"quote"),
            vault.path(),
            None,
            true
        )
        .is_err());
        assert!(write_vault(
            &Server {
                url: None,
                ..server_with("")
            },
            vault.path(),
            None,
            true
        )
        .is_err());
    }

    #[test]
    fn a_password_comes_from_the_first_line_of_standard_input() {
        assert_eq!(
            read_password("pw one\r\nignored\n".as_bytes()).unwrap(),
            "pw one"
        );
        assert!(read_password("".as_bytes()).is_err());
        assert!(read_password("\n".as_bytes()).is_err());
    }

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_missing_url_is_reported_before_anything_runs() {
        let error = config(&server(None, None)).err().unwrap();
        assert!(error.message().contains("--url"), "{}", error.message());
        assert!(matches!(error, Failure::Usage(_)));
        assert!(config(&server(Some("  "), None)).is_err());
    }

    #[test]
    fn the_password_file_wins_and_loses_only_its_line_ending() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("password");
        fs::write(&file, "secret word \r\n").unwrap();
        let cfg = config(&server(Some("https://x.test"), Some(file.clone()))).unwrap();
        assert_eq!(cfg.password, "secret word ");

        fs::write(&file, "\n").unwrap();
        let error = config(&server(Some("https://x.test"), Some(file)))
            .err()
            .unwrap();
        assert!(error.message().contains("is empty"), "{}", error.message());
        assert!(matches!(error, Failure::Usage(_)));

        let missing = dir.path().join("missing");
        let error = config(&server(Some("https://x.test"), Some(missing)))
            .err()
            .unwrap();
        assert!(
            error.message().contains("Cannot read password file"),
            "{}",
            error.message()
        );
    }

    #[test]
    fn a_failure_picks_its_exit_code() {
        assert_eq!(
            format!("{:?}", Failure::Locked("busy".into()).exit_code()),
            format!("{:?}", ExitCode::from(3))
        );
        assert_eq!(
            format!("{:?}", Failure::Other("no".into()).exit_code()),
            format!("{:?}", ExitCode::FAILURE)
        );
        assert_eq!(
            format!("{:?}", Failure::Protected("no".into()).exit_code()),
            format!("{:?}", ExitCode::from(4))
        );
        assert_eq!(
            format!("{:?}", Failure::Usage("no".into()).exit_code()),
            format!("{:?}", ExitCode::from(2))
        );
        assert_eq!(Failure::Usage(String::new()).code(), "usage");
        assert_eq!(Failure::Locked(String::new()).code(), "locked");
        assert_eq!(Failure::Protected(String::new()).code(), "protected");
        assert_eq!(Failure::Other(String::new()).code(), "error");
    }

    #[test]
    fn a_second_sync_on_the_same_vault_is_refused_while_the_first_runs() {
        let vault = tempfile::tempdir().unwrap();
        assert!(!is_syncing(vault.path()));
        fs::create_dir(vault.path().join(".helixnotes")).unwrap();
        let first = lock_vault(vault.path()).ok().unwrap();
        assert!(is_syncing(vault.path()));
        match lock_vault(vault.path()) {
            Err(Failure::Locked(_)) => {}
            _ => panic!("the second lock must be refused as Locked"),
        }
        drop(first);
        assert!(!is_syncing(vault.path()));
        assert!(lock_vault(vault.path()).is_ok());
    }

    #[test]
    fn status_keeps_the_last_success_through_a_later_failure() {
        let vault = tempfile::tempdir().unwrap();
        assert!(read_status(vault.path()).last_attempt.is_none());

        let summary = SyncSummary {
            uploaded: 2,
            ..Default::default()
        };
        record_status(vault.path(), Ok(&summary)).unwrap();
        let first = read_status(vault.path());
        assert!(first.last_error.is_none());
        assert_eq!(first.last_summary.unwrap()["uploaded"], 2);

        let error = Failure::Protected("stopped, here is why".to_string());
        record_status(vault.path(), Err(&error)).unwrap();
        let second = read_status(vault.path());
        assert_eq!(second.last_error.as_deref(), Some("stopped, here is why"));
        assert_eq!(second.last_error_code.as_deref(), Some("protected"));
        assert_eq!(second.last_success, first.last_success);
        assert_eq!(second.last_summary.unwrap()["uploaded"], 2);
    }

    #[test]
    fn conflicts_are_listed_for_an_existing_vault_only() {
        let vault = tempfile::tempdir().unwrap();
        fs::write(
            vault.path().join("A (conflict 2026-10-11 10-00-00).md"),
            "x",
        )
        .unwrap();
        assert!(list_conflicts(vault.path(), true).is_ok());
        assert!(list_conflicts(&vault.path().join("nope"), true).is_err());
    }
}
