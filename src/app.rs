use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::{Cli, ThemeArg, Transfer, When};
use crate::fs::{self, Cache, Group};
use crate::term::{self, Caps, Geometry, Plain};
use crate::tui;
use crate::ui::theme::{self, Mode};
use crate::view::{self, Ctx, Layout, Medium, Thumbs};

pub fn run(cli: &Cli) -> ExitCode {
    let resume = if cli.interactive { term::Resume::take() } else { None };
    match execute(cli, resume) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lx: {e}");
            ExitCode::from(2)
        }
    }
}

fn execute(cli: &Cli, resume: Option<term::Resume>) -> io::Result<bool> {
    if cli.help_json {
        writeln!(io::stdout().lock(), "{:#}", crate::cli::schema())?;
        return Ok(true);
    }
    if let Some(done) = env_command(cli) {
        return done.map(|()| true);
    }
    if cli.json {
        let (groups, ok) = Group::collect(&cli.paths, cli.all, cli.order());
        let mut out = BufWriter::with_capacity(1 << 16, io::stdout().lock());
        view::json::groups(&mut out, &groups, cli.all)?;
        out.flush()?;
        return Ok(ok);
    }

    let tty = io::stdout().is_terminal();
    let caps = probe(cli, tty);
    theme::init(mode(cli.theme, caps), caps.background);

    let medium = medium(cli.transfer, caps);
    let cache = (!cli.no_cache && medium != Medium::Off).then(Cache::open).flatten();
    let ctx = Ctx { geo: Geometry::detect(), thumbs: Thumbs { cache, medium }, all: cli.all, tty };
    if cli.interactive {
        let start = cli.paths.first().map_or(Path::new("."), PathBuf::as_path);
        if let Err(e) = start.metadata() {
            eprintln!("lx: {}", fs::explain(start, &e));
            return Ok(false);
        }
        tui::run(start, &ctx, cli.cwd_file.as_deref(), resume)?;
        return Ok(true);
    }
    if cli.tree || cli.du || cli.stats || cli.hex {
        let mut out = writer(tty);
        let ok = if cli.tree {
            view::tree::show(&mut out, &cli.paths, cli.depth, cli.all)?
        } else if cli.du {
            view::du::show(&mut out, &cli.paths, ctx.geo.cols)?
        } else if cli.stats {
            view::stats::show(&mut out, &cli.paths, cli.all)?
        } else {
            view::hex::paths(&mut out, &cli.paths)?
        };
        out.flush()?;
        return Ok(ok);
    }
    if cli.wants_cat() {
        return view::cat::paths(&cli.paths, &ctx, cli.paging);
    }

    let mut out = writer(tty);
    let ok = if cli.look {
        view::look::paths(&mut out, &cli.paths, &ctx)?
    } else {
        let (groups, ok) = Group::collect(&cli.paths, cli.all, cli.order());
        let layout = if cli.list {
            Layout::List
        } else if medium == Medium::Off {
            Layout::Plain
        } else {
            Layout::Icons(cli.size.columns())
        };
        view::groups(&mut out, groups, layout, cli.group, &ctx)?;
        ok
    };
    out.flush()?;
    Ok(ok)
}

/// The direnv side of lx, which never touches the terminal.
fn env_command(cli: &Cli) -> Option<io::Result<()>> {
    use crate::env::{self, nix};
    let path = cli.paths.first().map_or(Path::new("."), PathBuf::as_path);
    let print = |rc: PathBuf| writeln!(io::stdout().lock(), "{}", rc.display());
    if let Some(shell) = cli.completions {
        let mut cmd = <Cli as clap::CommandFactory>::command();
        clap_complete::generate(shell, &mut cmd, "lx", &mut io::stdout().lock());
        return Some(Ok(()));
    }
    Some(if let Some(shell) = cli.hook {
        env::hook(shell)
    } else if let Some(shell) = cli.env_diff {
        env::diff(shell)
    } else if cli.env_dump {
        env::dump()
    } else if cli.allow {
        env::allow(path)
    } else if cli.deny {
        env::deny(path)
    } else if cli.reload {
        env::reload(path)
    } else if let Some(r) = &cli.use_flake {
        nix::env(&nix::Source::Flake(r)).and_then(print)
    } else if let Some(f) = &cli.use_nix {
        nix::env(&nix::Source::File(f)).and_then(print)
    } else {
        return None;
    })
}

/// Buffered stdout; escape sequences are stripped when it is not a terminal.
fn writer(tty: bool) -> BufWriter<Box<dyn Write>> {
    let stdout = io::stdout().lock();
    let sink: Box<dyn Write> = if tty { Box::new(stdout) } else { Box::new(Plain::new(stdout)) };
    BufWriter::with_capacity(1 << 16, sink)
}

fn probe(cli: &Cli, tty: bool) -> Caps {
    match (graphics(cli.graphics), tty && !cli.plain) {
        (When::Never, _) | (When::Auto, false) => Caps::default(),
        (When::Auto, true) => term::probe(),
        (When::Always, interactive) => {
            Caps { graphics: true, ..if interactive { term::probe() } else { Caps::default() } }
        }
    }
}

/// `--graphics`, else `$LX_GRAPHICS`; dumb terminals and CI never get probed,
/// so nothing ever waits on a reply that will not come.
fn graphics(flag: When) -> When {
    use clap::ValueEnum;
    let env = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    if flag != When::Auto {
        return flag;
    }
    if let Some(w) = env("LX_GRAPHICS").and_then(|v| When::from_str(&v, true).ok()) {
        return w;
    }
    if env("TERM").as_deref() == Some("dumb") || env("CI").is_some() {
        return When::Never;
    }
    When::Auto
}

fn mode(theme: ThemeArg, caps: Caps) -> Mode {
    match theme {
        ThemeArg::Dark => Mode::Dark,
        ThemeArg::Light => Mode::Light,
        ThemeArg::Auto => {
            caps.background.map(theme::mode_for).or_else(theme::mode_from_env).unwrap_or(Mode::Dark)
        }
    }
}

fn medium(transfer: Transfer, caps: Caps) -> Medium {
    match transfer {
        _ if !caps.graphics => Medium::Off,
        Transfer::Direct => Medium::Direct,
        Transfer::Auto if !caps.files => Medium::Direct,
        Transfer::File | Transfer::Auto => Medium::File,
    }
}
