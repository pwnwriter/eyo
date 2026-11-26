use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::{Cli, ThemeArg, Transfer, When};
use crate::fs::{Cache, Group};
use crate::term::{self, Caps, Geometry};
use crate::tui;
use crate::ui::theme::{self, Mode};
use crate::view::{self, Ctx, Layout, Medium, Thumbs};

pub fn run(cli: &Cli) -> ExitCode {
    let resume = term::Resume::take();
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
    let tty = io::stdout().is_terminal();
    let caps = probe(cli, tty);
    theme::init(mode(cli.theme, caps), caps.background);

    let medium = medium(cli.transfer, caps);
    let cache = (!cli.no_cache && medium != Medium::Off).then(Cache::open).flatten();
    let ctx = Ctx { geo: Geometry::detect(), thumbs: Thumbs { cache, medium }, all: cli.all, tty };
    if cli.interactive {
        let start = cli.paths.first().map_or(Path::new("."), PathBuf::as_path);
        tui::run(start, &ctx, cli.cwd_file.as_deref(), resume)?;
        return Ok(true);
    }
    if cli.wants_cat() {
        return view::cat::paths(&cli.paths, &ctx, cli.paging);
    }

    let mut out = BufWriter::with_capacity(1 << 16, io::stdout().lock());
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

fn probe(cli: &Cli, tty: bool) -> Caps {
    match (cli.graphics, tty && !cli.plain) {
        (When::Never, _) | (When::Auto, false) => Caps::default(),
        (When::Auto, true) => term::probe(),
        (When::Always, interactive) => {
            Caps { graphics: true, ..if interactive { term::probe() } else { Caps::default() } }
        }
    }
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
