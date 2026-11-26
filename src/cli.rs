use std::path::PathBuf;

use clap::{Parser, ValueEnum};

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
}

impl Cli {
    pub fn wants_cat(&self) -> bool {
        self.cat
            || (!self.list && !self.look && !self.group && !self.interactive)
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
