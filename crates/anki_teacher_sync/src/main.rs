//! Pushes the target Anki deck to the "English Teacher — Vocabulary" Google Doc
//! through the Apps Script web app in `gas/`. One run does one push; a systemd
//! user timer runs it every few hours. See claude_teacher.md, phases 2 and 3.
//!
//! Logs go to stderr; `--dry-run` prints the payload to stdout.

mod config;
mod vocab;
mod webapp;

use anki_core::anki::{invoke, sync_anki};
use anki_core::utils::compute_hash;
use chrono::{Local, SecondsFormat};
use clap::Parser;
use config::Config;
use reqwest::blocking::Client;
use serde_json::json;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(about = "Push Anki vocabulary to the English Teacher Google Doc")]
struct Args {
    /// Print the JSON that would be sent, without sending it or syncing AnkiWeb
    #[arg(long)]
    dry_run: bool,
    /// Push even if the vocabulary hasn't changed since the last push
    #[arg(long)]
    force: bool,
    /// Config file [default: ~/.config/anki-teacher/config.toml]
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    let config_path = match &args.config {
        Some(path) => path.clone(),
        None => config::default_path()?,
    };
    let cfg = Config::load(&config_path)?;
    if !args.dry_run {
        cfg.check_webapp()?;
    }

    // Generous, because a `sync` can take a while.
    let anki = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    if !anki_is_running(&anki)? {
        // Not an error: the timer tries again on its next tick.
        eprintln!("Anki not running (AnkiConnect is unreachable); nothing to do");
        return Ok(());
    }

    if cfg.sync_before {
        if args.dry_run {
            eprintln!("dry run: skipping the AnkiWeb sync");
        } else if let Err(e) = sync_anki(&anki) {
            // Local data is still worth pushing; reviews from other devices just miss this run.
            eprintln!("warning: AnkiWeb sync failed, pushing local data: {e}");
        }
    }

    let items = vocab::collect(&anki, &cfg.deck, cfg.max_items, cfg.meaning_max_chars)?;
    let payload = json!({
        "deck": cfg.deck,
        "generated_at": Local::now().to_rfc3339_opts(SecondsFormat::Secs, false),
        "items": items,
    });

    if args.dry_run {
        println!("{}", serde_json::to_string_pretty(&payload)?);
        eprintln!("dry run: {} expressions, nothing sent", items.len());
        return Ok(());
    }

    // Skip unchanged pushes so the Doc's revision history only shows real changes.
    let hash = compute_hash(&serde_json::to_string(&(&cfg.deck, &items))?);
    let hash_path =
        config::xdg_dir("XDG_STATE_HOME", ".local/state")?.join("anki-teacher/last_hash");
    if !args.force && read_last_hash(&hash_path).as_deref() == Some(hash.as_str()) {
        eprintln!("vocabulary unchanged since the last push; skipping (--force pushes anyway)");
        return Ok(());
    }

    let web = Client::builder().timeout(Duration::from_secs(60)).build()?;
    let reply = webapp::call(
        &web,
        &cfg.webapp_url,
        &cfg.token,
        "updateVocabulary",
        payload,
    )?;
    let written = reply["count"].as_u64();
    if written != Some(items.len() as u64) {
        return Err(format!("web app wrote {written:?} rows, expected {}", items.len()).into());
    }

    save_last_hash(&hash_path, &hash)?;
    eprintln!(
        "pushed {} expressions from deck \"{}\"",
        items.len(),
        cfg.deck
    );
    Ok(())
}

/// False when nothing answers on AnkiConnect's port, which means Anki Desktop is closed.
fn anki_is_running(client: &Client) -> Result<bool, Box<dyn Error>> {
    match invoke::<i64>(client, "version", json!({})) {
        Ok(_) => Ok(true),
        Err(e)
            if e.downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_connect) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

fn read_last_hash(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

fn save_last_hash(path: &Path, hash: &str) -> Result<(), Box<dyn Error>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, hash)?;
    Ok(())
}
