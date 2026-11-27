use std::path::PathBuf;

use clap::{CommandFactory, Parser, ValueEnum};
use serde_json::{Value, json};

use crate::env::Shell;
use crate::fs::{Order, SortKey};

/// `ls` with previews: a Finder-like grid for terminals that speak the kitty
/// graphics protocol, such as kitty or Ghostty.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// Files or directories to show.
    #[arg(default_value = ".")]
    pub paths: Vec<PathBuf>,

    /// Include entries starting with a dot.
    #[arg(short, long)]
    pub all: bool,

    /// List view: small icons with size, kind and date columns.
    #[arg(short = 'l', long = "list", conflicts_with = "look")]
    pub list: bool,

    /// Quick Look: a big preview of each path with a Get Info panel.
    #[arg(short = 'p', long = "look")]
    pub look: bool,

    /// Interactive file manager.
    #[arg(short, long, conflicts_with_all = ["list", "look", "cat"])]
    pub interactive: bool,

    /// With -i: write the last directory here on quit, for cd-on-exit.
    #[arg(long, value_name = "FILE", requires = "interactive")]
    pub cwd_file: Option<PathBuf>,

    /// Print files highlighted, like bat (default when every path is a file).
    #[arg(short, long, conflicts_with_all = ["list", "look"])]
    pub cat: bool,

    /// When to page printed files.
    #[arg(long, value_enum, default_value_t = Paging::Auto)]
    pub paging: Paging,

    /// Group entries by kind, like Finder's "Use Groups".
    #[arg(short = 'G', long)]
    pub group: bool,

    /// Colour scheme; `auto` asks the terminal for its background.
    #[arg(long, value_enum, default_value_t = ThemeArg::Auto)]
    pub theme: ThemeArg,

    /// Thumbnail size.
    #[arg(short, long, value_enum, default_value_t = Size::Medium)]
    pub size: Size,

    /// Sort order (folders always come first).
    #[arg(long, value_enum, default_value_t = SortKey::Name)]
    pub sort: SortKey,

    /// Sort by modification time, newest first.
    #[arg(short = 't', conflicts_with = "sort")]
    pub by_time: bool,

    /// Sort by size, largest first.
    #[arg(short = 'S', conflicts_with_all = ["sort", "by_time"])]
    pub by_size: bool,

    /// Reverse the sort order.
    #[arg(short, long)]
    pub reverse: bool,

    /// How pixels reach the terminal.
    #[arg(long, value_enum, default_value_t = Transfer::Auto)]
    pub transfer: Transfer,

    /// Whether to draw images.
    #[arg(long, value_enum, default_value_t = When::Auto)]
    pub graphics: When,

    /// Skip the thumbnail cache.
    #[arg(long)]
    pub no_cache: bool,

    /// Plain text listing, no graphics.
    #[arg(long)]
    pub plain: bool,

    /// Tree view with git state and sizes, skipping what git ignores (-a: everything).
    #[arg(short = 'T', long, conflicts_with_all = ["interactive", "look", "list", "json"])]
    pub tree: bool,

    /// With --tree: how many levels deep.
    #[arg(short = 'L', long, value_name = "N", requires = "tree")]
    pub depth: Option<usize>,

    /// Disk usage of everything in a folder, largest first, like du and dust.
    #[arg(long, conflicts_with_all = ["interactive", "look", "list", "json", "tree"])]
    pub du: bool,

    /// Lines of code per language, like tokei, skipping what git ignores.
    #[arg(long, conflicts_with_all = ["interactive", "look", "list", "json", "tree", "du"])]
    pub stats: bool,

    /// Hex dump, like hexyl.
    #[arg(long, conflicts_with_all = ["interactive", "look", "list", "json", "tree", "du", "stats"])]
    pub hex: bool,

    /// One JSON object per entry (NDJSON), for scripts and agents.
    #[arg(long, conflicts_with_all = ["interactive", "look", "cat", "list", "group"])]
    pub json: bool,

    /// Describe every flag, exit code and JSON field as JSON, then exit.
    #[arg(long)]
    pub help_json: bool,

    /// Print the shell hook that replaces direnv: eval "$(lx --hook zsh)".
    #[arg(long, value_enum, value_name = "SHELL")]
    pub hook: Option<Shell>,

    /// Approve the .envrc for PATH (with only a flake.nix, write `use flake` first).
    #[arg(long)]
    pub allow: bool,

    /// Revoke approval of the .envrc for PATH.
    #[arg(long)]
    pub deny: bool,

    /// Rebuild cached Nix shells for PATH and reload its .envrc.
    #[arg(long)]
    pub reload: bool,

    /// Print shell completions.
    #[arg(long, value_enum, value_name = "SHELL")]
    pub completions: Option<clap_complete::Shell>,

    #[arg(long, hide = true, value_enum, value_name = "SHELL")]
    pub env_diff: Option<Shell>,

    #[arg(long, hide = true)]
    pub env_dump: bool,

    #[arg(long, hide = true, value_name = "REF")]
    pub use_flake: Option<String>,

    #[arg(long, hide = true, value_name = "FILE")]
    pub use_nix: Option<PathBuf>,
}

impl Cli {
    pub fn wants_cat(&self) -> bool {
        self.cat
            || (!self.list
                && !self.look
                && !self.group
                && !self.interactive
                && !self.json
                && !self.hex)
                && self.paths.iter().all(|p| p.is_file())
    }

    pub fn order(&self) -> Order {
        let key = match (self.by_time, self.by_size) {
            (true, _) => SortKey::Time,
            (_, true) => SortKey::Size,
            _ => self.sort,
        };
        Order { key, reverse: self.reverse }
    }
}

/// Everything an agent needs to drive lx, from `--help-json`.
pub fn schema() -> Value {
    let cmd = Cli::command();
    let flags: Vec<Value> = cmd
        .get_arguments()
        .filter(|a| !a.is_hide_set())
        .map(|a| {
            json!({
                "name": a.get_id().as_str(),
                "long": a.get_long().map(|l| format!("--{l}")),
                "short": a.get_short().map(|s| format!("-{s}")),
                "help": a.get_help().map(ToString::to_string),
                "takes_value": a.get_action().takes_values(),
                "values": a.get_possible_values().iter().map(|v| v.get_name()).collect::<Vec<_>>(),
                "default": a.get_default_values().iter().map(|v| v.to_string_lossy()).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "name": cmd.get_name(),
        "version": cmd.get_version(),
        "about": cmd.get_about().map(ToString::to_string),
        "flags": flags,
        "exit_codes": {
            "0": "success",
            "1": "some paths could not be read (each one is reported on stderr)",
            "2": "usage error or failure",
        },
        "json_fields": {
            "path": "path as given or joined to the listed folder",
            "name": "file name",
            "kind": "folder | image | vector | code | text | pdf | video | audio | archive | executable | binary | empty | broken-link",
            "type": "Finder-style description, e.g. \"Rust source\"",
            "size": "bytes (files only)",
            "items": "entries inside (folders only)",
            "modified": "RFC 3339, UTC",
            "hidden": "name starts with a dot",
            "symlink": "present and true for symbolic links",
            "executable": "present and true for executables",
            "lines": "line count (text files up to 8 MiB)",
            "width": "pixels (raster images)",
            "height": "pixels (raster images)",
            "git": "clean | modified | added | deleted | renamed | untracked | ignored | conflicted (inside a repository)",
            "tags": "freedesktop tags (user.xdg.tags)",
        },
        "environment": {
            "LX_GRAPHICS": "auto | always | never: default for --graphics",
            "TERM=dumb, CI": "skip the terminal probe; text only",
            "OSC7577_TOKEN": "set by the terminal: lx -i registers how to resume after a restart",
            "LX_ENV": "set by the shell hook (lx --hook): what .envrc is loaded",
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Size {
    Small,
    Medium,
    Large,
    Huge,
}

impl Size {
    /// Tile width in terminal cells.
    pub fn columns(self) -> u16 {
        match self {
            Self::Small => 8,
            Self::Medium => 11,
            Self::Large => 16,
            Self::Huge => 24,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Transfer {
    /// Probe the terminal and pick the fastest working medium.
    Auto,
    /// Hand the terminal a file path (local sessions; zero-copy from cache).
    File,
    /// Stream base64 PNG over the tty (works over SSH).
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ThemeArg {
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum When {
    /// Probe the terminal.
    Auto,
    /// Emit graphics without asking (tmux passthrough, recordings).
    Always,
    /// Text only.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Paging {
    Auto,
    Always,
    Never,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    /// Catches clashing flags, which clap only checks in debug builds.
    #[test]
    fn cli_is_consistent() {
        super::Cli::command().debug_assert();
    }
}
