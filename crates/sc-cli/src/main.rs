//! `sc-aio-cli`: SC All-In-One from the command line.
//!
//! Handy as a one-click desktop shortcut: `sc-aio-cli fix --pause`.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sc_core::attributes::Group;
use sc_core::data::{Config, DataDir};
use sc_core::joysticks::Status;
use sc_core::{game, launch, ops, profiles};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "sc-aio-cli",
    version,
    about = "Fix Star Citizen joystick numbers, save and restore settings profiles, and start your companion apps."
)]
struct Cli {
    /// Game version to work on, e.g. LIVE or PTU. Defaults to the one last
    /// picked in the app, else LIVE.
    #[arg(long, global = true)]
    channel: Option<String>,
    /// The StarCitizen folder, if it is not found automatically.
    #[arg(long, global = true)]
    install: Option<PathBuf>,
    /// Wait for Enter before closing, so a desktop shortcut's window stays
    /// open long enough to read.
    #[arg(long, global = true)]
    pause: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show what was found and the state of your joysticks.
    Status,
    /// Remember the current joystick setup as the right one. Do this while
    /// your bindings work.
    Remember,
    /// Move each device's bindings to the number the game gives it now.
    Fix {
        /// Show what would change without changing anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Saved profiles of your settings.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Start every enabled "Launch with" program. The modules in "Launch
    /// all" are left to the app, which looks after them while they run.
    Launch,
    /// Key mapping: stick buttons that hold keys or move the mouse.
    #[command(subcommand)]
    Keys(KeysCommand),
    /// Update this tool to the newest release, keeping your data.
    Update {
        /// Only say whether there is a newer version.
        #[arg(long)]
        check: bool,
    },
    /// Modules: SC Watch, the Mining overlay and SC Watch MFD, each in its own
    /// folder under `modules` beside this program.
    #[command(subcommand)]
    Module(ModuleCommand),
    /// StarStrings: MrKraken's community text for the game, put into the
    /// game version's own folder.
    #[command(subcommand)]
    Strings(StringsCommand),
}

#[derive(Subcommand)]
enum StringsCommand {
    /// Where it is installed, and whether a newer pack is out.
    Status,
    /// Install it into the game version, or update it to the newest pack.
    /// A user.cfg choosing another language is changed to English; one
    /// choosing none has the line added; with none at all, StarStrings' own
    /// goes in.
    Install,
    /// Take it out of the game version and undo its user.cfg change.
    Remove,
}

#[derive(Subcommand)]
enum ModuleCommand {
    /// List the modules and what is installed.
    List {
        /// Also ask GitHub for each one's newest release.
        #[arg(long)]
        check: bool,
    },
    /// Install a module, or update it to its newest release. Its data is
    /// kept. It must not be running.
    Install {
        /// sc-watch, mining-overlay or mfd.
        name: String,
    },
    /// Remove a module's programs. Its data folder is kept.
    Remove {
        /// sc-watch, mining-overlay or mfd.
        name: String,
    },
}

#[derive(Subcommand)]
enum KeysCommand {
    /// List key mappings.
    List,
    /// Import a JoyToKey profile (.cfg).
    Import {
        file: PathBuf,
        /// Name for the mapping; defaults to the file name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Show each button and hat press as the tool reads it, without sending
    /// anything. Compare the numbers with the game's. Ctrl+C to stop.
    Watch,
    /// Run a key mapping until Ctrl+C. Defaults to the one picked in the app.
    Run { name: Option<String> },
}

#[derive(Subcommand)]
enum ProfileCommand {
    /// List saved profiles.
    List,
    /// Save the current settings as a profile.
    Save {
        name: String,
        /// Replace a profile with the same name.
        #[arg(long)]
        force: bool,
    },
    /// Put a profile's settings back.
    Restore {
        name: String,
        /// What to restore, comma-separated: controls, user-cfg, graphics,
        /// display, audio, head-tracking, gameplay, other.
        #[arg(long, value_delimiter = ',', default_value = "controls,user-cfg,graphics,display")]
        parts: Vec<String>,
    },
    /// Delete a profile.
    Delete { name: String },
}

fn main() {
    let cli = Cli::parse();
    let pause = cli.pause;
    let code = match run(cli) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Error: {e:#}");
            1
        }
    };
    if pause {
        eprintln!("\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(code);
}

fn run(cli: Cli) -> Result<()> {
    let data = DataDir::locate()?;
    let config = Config::load(&data)?;
    let channel = || ops::select_channel(&config, cli.install.as_deref(), cli.channel.as_deref());

    match cli.command {
        Command::Status => status(&data, &config, &channel()?),
        Command::Remember => {
            let ch = channel()?;
            let set = ops::remember(&data, &ch)?;
            println!("Remembered {} joysticks for {}:", set.devices.len(), ch.name);
            for d in &set.devices {
                println!("  js{}  {}", d.instance, d.device.name);
            }
            Ok(())
        }
        Command::Fix { dry_run } => {
            let ch = channel()?;
            let out = ops::fix_joysticks(&data, &ch, &BTreeMap::new(), dry_run)?;
            if out.plan.is_noop() {
                println!("Nothing to fix: every device's bindings are on the number the game gives it.");
                return Ok(());
            }
            for (device, from, to) in &out.plan.moves {
                println!("  {}: bindings js{from} -> js{to}", device.name);
            }
            for (label, from, to) in &out.plan.parked {
                println!("  {label} (not connected): bindings js{from} -> js{to}, out of the way");
            }
            if out.written {
                println!("Fixed {}.", ch.name);
                if let Some(b) = out.backup {
                    println!("Backup: {}", b.display());
                }
            } else {
                println!("Dry run: nothing was changed.");
            }
            Ok(())
        }
        Command::Profile(cmd) => profile(&data, cmd, channel),
        Command::Keys(cmd) => keys(&data, &config, cmd),
        Command::Update { check } => self_update(check),
        Command::Module(cmd) => module(cmd),
        Command::Strings(cmd) => strings(&data, cmd, channel),
        Command::Launch => {
            let enabled = config.launch.iter().filter(|i| i.enabled).count();
            let modules: Vec<&str> = config.modules_to_launch().iter().map(|id| id.name()).collect();
            if !modules.is_empty() {
                println!("Not started, as only the app runs modules: {}.", modules.join(", "));
            }
            if enabled == 0 {
                println!("No programs to launch. Add some on the app's \"Launch with\" page.");
                return Ok(());
            }
            let failed = launch::launch_all(&config.launch);
            for (name, err) in &failed {
                eprintln!("  {name}: {err}");
            }
            println!("Started {} of {enabled}.", enabled - failed.len());
            Ok(())
        }
    }
}

fn module_id(name: &str) -> Result<sc_core::modules::ModuleId> {
    use sc_core::modules::ModuleId;
    ModuleId::from_key(name).with_context(|| {
        let keys: Vec<&str> = ModuleId::ALL.iter().map(|m| m.key()).collect();
        format!("no module called \"{name}\"; there are {}", keys.join(" and "))
    })
}

fn module(cmd: ModuleCommand) -> Result<()> {
    use sc_core::modules::{self, ModuleId, Modules, Scan};
    let mods = Modules::locate()?;
    match cmd {
        ModuleCommand::List { check } => {
            println!("Modules folder: {}", mods.root.display());
            let scan = Scan::now();
            for id in ModuleId::ALL {
                let mut line = match mods.installed(id) {
                    Some(i) => format!("{} installed", i.label()),
                    None => "not installed".to_string(),
                };
                if scan.running(id) {
                    line.push_str(", running");
                }
                if check {
                    match modules::latest(id) {
                        Ok(Some(r)) => line.push_str(&format!("; newest {}", r.tag)),
                        Ok(None) => line.push_str("; no published release yet"),
                        Err(e) => line.push_str(&format!("; could not check: {e:#}")),
                    }
                }
                println!("  {:<16}{:<16}{line}", id.key(), id.name());
            }
            Ok(())
        }
        ModuleCommand::Install { name } => {
            let id = module_id(&name)?;
            let release = modules::latest(id)?
                .with_context(|| format!("{id} has no published release for this system yet"))?;
            if let Some(i) = mods.installed(id)
                && !i.outdated_by(&release)
            {
                println!("{id} {} is the newest version.", i.label());
                return Ok(());
            }
            println!("Installing {id} {} into {}", release.tag, mods.dir(id).display());
            let mut shown = 0;
            let installed = mods.install(id, &release, |done, total| {
                if let Some(total) = total {
                    let pct = (done * 100 / total.max(1)) as usize;
                    if pct >= shown + 10 {
                        shown = pct - pct % 10;
                        eprint!("{shown}% ");
                    }
                }
            })?;
            eprintln!();
            println!(
                "{id} {} is installed. Its data is in {}",
                installed.label(),
                mods.data_dir(id).display()
            );
            Ok(())
        }
        ModuleCommand::Remove { name } => {
            let id = module_id(&name)?;
            if mods.installed(id).is_none() {
                println!("{id} is not installed.");
                return Ok(());
            }
            let kept = mods.remove(id)?;
            println!("{id} was removed.{}", if kept { " Its data is kept." } else { "" });
            Ok(())
        }
    }
}

fn strings(
    data: &DataDir,
    cmd: StringsCommand,
    channel: impl Fn() -> Result<sc_core::install::Channel>,
) -> Result<()> {
    use sc_core::starstrings::{self, Health, Pack};
    use sc_core::user_cfg::LanguageChange;
    match cmd {
        StringsCommand::Status => {
            let records = starstrings::records(data)?;
            let mut newest = BTreeMap::new();
            for r in &records {
                let latest = newest.entry(r.pack.name()).or_insert_with(|| starstrings::latest(r.pack));
                let name =
                    r.game_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let health = match starstrings::health(r) {
                    Health::Good => "in place".to_string(),
                    Health::Gone => "its text is gone, perhaps taken out by a game update".to_string(),
                    Health::Replaced => "its global.ini was replaced since".to_string(),
                    Health::LanguageOff(l) => {
                        format!("user.cfg chooses {} now", l.as_deref().unwrap_or("no language"))
                    }
                };
                let update = match latest {
                    Ok(Some(n)) if n.id != r.id => format!("; a newer pack is out, from {}", n.label),
                    Ok(Some(_)) => "; the newest pack".to_string(),
                    Ok(None) => "; no pack is published just now".to_string(),
                    Err(e) => format!("; could not check: {e:#}"),
                };
                println!("  {name:<8}pack from {} (installed {}): {health}{update}", r.label, r.installed);
                println!("          {}", r.game_dir.display());
            }
            if let Ok(ch) = channel()
                && !records.iter().any(|r| r.game_dir == ch.dir)
            {
                println!("StarStrings is not installed in {} ({}).", ch.name, ch.dir.display());
                if Pack::for_channel(&ch.name).is_some() {
                    println!(
                        "Installing it {}.",
                        match starstrings::cfg_plan(&ch) {
                            LanguageChange::Already =>
                                "leaves user.cfg as it is: it chooses English".to_string(),
                            LanguageChange::Replaced { previous } =>
                                format!("changes user.cfg's language from {previous} to English"),
                            LanguageChange::Added => "adds g_language = english to user.cfg".to_string(),
                            LanguageChange::Created => "puts StarStrings' own user.cfg in".to_string(),
                        }
                    );
                }
            }
            Ok(())
        }
        StringsCommand::Install => {
            let ch = channel()?;
            let pack = Pack::for_channel(&ch.name).with_context(|| {
                format!("StarStrings has text for LIVE and the PTU only, not {}", ch.name)
            })?;
            let release = starstrings::latest(pack)?.context(
                "no StarStrings pack is published just now; MrKraken replaces it after each game patch, so try again in a few minutes",
            )?;
            if let Some(r) = starstrings::record(data, &ch)?
                && r.id == release.id
                && starstrings::health(&r) == Health::Good
            {
                println!("StarStrings in {} is the newest pack, from {}.", ch.name, r.label);
                return Ok(());
            }
            println!("Downloading the StarStrings pack from {}...", release.label);
            let zip = starstrings::download(&release, |_, _| {})?;
            let out = starstrings::install(data, &ch, &release, &zip)?;
            if !out.changed {
                println!("StarStrings in {} was up to date already.", ch.name);
                return Ok(());
            }
            println!("StarStrings is in {}.", ch.name);
            for f in &out.record.files {
                println!("  {}", f.path.display());
            }
            match &out.record.cfg {
                _ if !out.cfg_changed => {}
                LanguageChange::Replaced { previous } => {
                    println!(
                        "user.cfg chose {previous}; it chooses English now. Removing StarStrings puts {previous} back."
                    )
                }
                LanguageChange::Added => println!("g_language = english was added to user.cfg."),
                LanguageChange::Created => println!("There was no user.cfg, so StarStrings' own was put in."),
                LanguageChange::Already => {}
            }
            if let Some(b) = out.backup {
                println!("Backup of what it changed: {}", b.display());
            }
            if game::is_running() {
                println!("Star Citizen is running: it shows the new text the next time it starts.");
            }
            Ok(())
        }
        StringsCommand::Remove => {
            let ch = channel()?;
            let out = starstrings::remove(data, &ch)?;
            println!("StarStrings was removed from {}.", ch.name);
            if let Some(lang) = out.language {
                println!("user.cfg chooses {lang} again.");
            }
            if out.cfg_deleted {
                println!("The user.cfg it made was deleted.");
            }
            for f in out.kept {
                println!(
                    "Left in place, since it was replaced after StarStrings put it there: {}",
                    f.display()
                );
            }
            if let Some(b) = out.backup {
                println!("Backup of user.cfg before: {}", b.display());
            }
            Ok(())
        }
    }
}

fn self_update(check_only: bool) -> Result<()> {
    use sc_core::update;
    let current = update::current_version();
    let Some(release) = update::check()? else {
        println!("You have the newest version ({current}).");
        return Ok(());
    };
    println!("Version {} is available (you have {current}): {}", release.version, release.page_url);
    if check_only {
        return Ok(());
    }
    if let Ok(dir) = update::install_dir() {
        update::clean_up(&dir);
    }
    let mut shown = 0;
    let dir = update::install(&release, |done, total| {
        if let Some(total) = total {
            let pct = (done * 100 / total.max(1)) as usize;
            if pct >= shown + 10 {
                shown = pct - pct % 10;
                eprint!("{shown}% ");
            }
        }
    })?;
    eprintln!();
    println!("Updated {} to version {}. Restart the app if it is open.", dir.display(), release.version);
    Ok(())
}

fn keys(data: &DataDir, config: &Config, cmd: KeysCommand) -> Result<()> {
    use sc_core::keyemu::Runner;
    use sc_core::keymap;
    match cmd {
        KeysCommand::List => {
            let all = keymap::list(data)?;
            if all.is_empty() {
                println!("No key mappings yet. Import one with: sc-aio-cli keys import <file.cfg>");
            }
            for p in all {
                let active = config.key_mapping.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&p.name));
                println!("{}{}", p.name, if active { "  (in use)" } else { "" });
                for stick in &p.sticks {
                    let assigned =
                        if stick.device.is_some() { "" } else { "  [not assigned to a device yet]" };
                    println!("  {}{assigned}", stick.title());
                    for m in &stick.mappings {
                        println!("    {:18} {}", m.input.label(), m.action.label());
                    }
                }
            }
            Ok(())
        }
        KeysCommand::Import { file, name } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("could not read {}", file.display()))?;
            let name = name.unwrap_or_else(|| {
                file.file_stem()
                    .map(|s| s.to_string_lossy().replace('_', " "))
                    .unwrap_or_else(|| "Imported".into())
            });
            if keymap::load(data, &name).is_ok() {
                anyhow::bail!(
                    "a key mapping called \"{name}\" already exists; pass --name to choose another"
                );
            }
            let import = keymap::import_joytokey(&name, &text)?;
            keymap::save(data, &import.profile)?;
            println!(
                "Imported \"{name}\": {} mappings on {} sticks.",
                import.profile.mapping_count(),
                import.profile.sticks.len()
            );
            for s in &import.skipped {
                println!("  skipped: {s}");
            }
            println!("Next, tell the app which stick is which on its Key mapping page.");
            Ok(())
        }
        KeysCommand::Watch => {
            let runner = Runner::start(keymap::KeyProfile::new("watch"), false)?;
            follow(&runner, "Press buttons or move hats on your sticks. Ctrl+C to stop.")
        }
        KeysCommand::Run { name } => {
            let name = name
                .or_else(|| config.key_mapping.clone())
                .context("no key mapping picked; pass its name (see `sc-aio-cli keys list`)")?;
            let profile = keymap::load(data, &name)?;
            let runner = Runner::start(profile, true)?;
            follow(&runner, &format!("Running \"{name}\". Ctrl+C to stop."))
        }
    }
}

/// Print the sticks found and every press until the process is stopped.
fn follow(runner: &sc_core::keyemu::Runner, intro: &str) -> Result<()> {
    std::thread::sleep(std::time::Duration::from_millis(300));
    let status = runner.status();
    if let Some(e) = &status.error {
        anyhow::bail!("{e}");
    }
    if status.sticks.is_empty() {
        if cfg!(windows) {
            println!("No sticks found. Check they are plugged in.");
        } else {
            println!("No sticks found. If they are plugged in, your user may not be allowed to read them.");
        }
    }
    for s in &status.sticks {
        let used = match s.profile_stick {
            Some(_) => "  (mapped)",
            None => "",
        };
        println!(
            "Found {} ({}), {} buttons, {} hats{used}",
            s.device.name,
            s.device.hardware_label(),
            s.buttons,
            s.hats
        );
    }
    println!("{intro}");
    let mut last = std::time::Instant::now();
    while runner.is_running() {
        let status = runner.status();
        for seen in status.recent.iter().rev().filter(|s| s.at > last) {
            println!("  {}: {}", seen.device.name, seen.input.label());
        }
        if let Some(newest) = status.recent.front() {
            last = last.max(newest.at);
        }
        if let Some(e) = status.error {
            anyhow::bail!("{e}");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

fn status(data: &DataDir, config: &Config, ch: &sc_core::install::Channel) -> Result<()> {
    let root = ch.dir.parent().context("game version folder has no parent")?;
    let versions: Vec<String> = sc_core::install::channels(root).into_iter().map(|c| c.name).collect();
    println!("Star Citizen   {}  ({})", root.display(), versions.join(", "));
    println!("Game version   {}", ch.name);
    println!("Game           {}", if game::is_running() { "running" } else { "not running" });
    println!("Data folder    {}{}", data.root.display(), if data.portable { " (portable)" } else { "" });
    println!("Launch with    {} programs", config.launch.iter().filter(|i| i.enabled).count());
    println!();

    let state = ops::joystick_state(data, ch);
    if let Some(problem) = &state.problem {
        println!("{problem}");
        return Ok(());
    }
    if !state.repeats.is_empty() {
        println!("Warning: {}.", capitalise(&ops::repeats_problem(&state.repeats)));
        println!("Start the game with your devices plugged in, then close it, before fixing or remembering.");
        println!("Remember the setup only if you really have that many identical devices.");
        println!("Restoring a profile now keeps the profile's own numbers.");
        println!();
    }
    let Some(set) = &state.set else {
        println!("No joystick setup remembered yet. While your bindings work, run:");
        println!("  sc-aio-cli remember");
        return Ok(());
    };
    println!("Joysticks (remembered {}):", set.saved_at);
    let width = state.rows.iter().map(|r| r.device.name.len()).max().unwrap_or(6).max(6);
    println!("  {:width$}  {:12}  {:14}  {:8}  STATUS", "DEVICE", "BINDINGS ON", "GAME USES NOW", "BINDINGS");
    let js = |n: Option<u32>| n.map_or("-".to_string(), |n| format!("js{n}"));
    for r in &state.rows {
        let status = match r.status() {
            Status::Ok => "OK",
            Status::Moved => "MOVED",
            Status::NotConnected => "not connected",
            Status::New => "new",
            Status::Unclear => "unclear",
        };
        println!(
            "  {:width$}  {:12}  {:14}  {:8}  {status}",
            r.device.name,
            js(r.bindings_on),
            js(r.now),
            r.bindings
        );
    }
    let moved = state.rows.iter().filter(|r| r.status() == Status::Moved).count();
    if moved > 0 {
        println!(
            "\n{moved} device(s) have new numbers. Run `sc-aio-cli fix` to move their bindings to them."
        );
    }
    Ok(())
}

fn profile(
    data: &DataDir,
    cmd: ProfileCommand,
    channel: impl Fn() -> Result<sc_core::install::Channel>,
) -> Result<()> {
    match cmd {
        ProfileCommand::List => {
            let all = profiles::list(data)?;
            if all.is_empty() {
                println!("No profiles yet. Save one with: sc-aio-cli profile save <name>");
            }
            for p in all {
                let mut parts = Vec::new();
                if p.has_controls() {
                    parts.push("controls")
                }
                if p.has_attributes() {
                    parts.push("settings")
                }
                if p.has_user_cfg() {
                    parts.push("user.cfg")
                }
                println!(
                    "  {:24} {}  from {}  [{}]",
                    p.meta.name,
                    p.meta.created,
                    p.meta.from_channel,
                    parts.join(", ")
                );
            }
            Ok(())
        }
        ProfileCommand::Save { name, force } => {
            let ch = channel()?;
            let p = profiles::save(data, &name, &ch, force)?;
            println!("Saved \"{}\" from {}.", p.meta.name, ch.name);
            Ok(())
        }
        ProfileCommand::Restore { name, parts } => {
            let ch = channel()?;
            let p = profiles::find(data, &name)?;
            let mut opts = ops::RestoreOptions { controls: false, user_cfg: false, groups: BTreeSet::new() };
            for part in parts.iter().map(|s| s.trim().to_ascii_lowercase()) {
                match part.as_str() {
                    "controls" => opts.controls = true,
                    "user-cfg" => opts.user_cfg = true,
                    "settings" | "all-settings" => opts.groups.extend(Group::ALL),
                    other => {
                        let g = Group::from_cli_name(other)
                            .with_context(|| format!("unknown part \"{other}\""))?;
                        opts.groups.insert(g);
                    }
                }
            }
            let out = ops::restore_profile(data, &p, &ch, &opts)?;
            println!("Restored \"{}\" into {}.", p.meta.name, ch.name);
            if let Some(plan) = &out.controls {
                println!("  Controls: restored");
                if !out.ignored_repeats.is_empty() {
                    println!(
                        "    The game's file listed {}, so the profile's own numbers were kept",
                        sc_core::joysticks::describe_repeats(&out.ignored_repeats)
                    );
                }
                for (device, from, to) in &plan.moves {
                    println!(
                        "    {} was js{from} in the profile, is js{to} now: bindings moved",
                        device.name
                    );
                }
            }
            if let Some(stats) = &out.attributes {
                println!("  Settings: {} changed, {} added", stats.changed, stats.added);
            }
            if out.user_cfg {
                println!("  user.cfg: restored");
            }
            if let Some(b) = out.backup {
                println!("Backup: {}", b.display());
            }
            Ok(())
        }
        ProfileCommand::Delete { name } => {
            profiles::delete(data, &name)?;
            println!("Deleted \"{name}\".");
            Ok(())
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
