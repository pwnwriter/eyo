//! Little icons for text listings: one Nerd Font glyph per entry, coloured
//! from the theme. Text only, so they cost nothing to draw.

use std::sync::OnceLock;

use crate::fs::{Entry, Kind};
use crate::ui::theme::{self, ansi};

static ON: OnceLock<bool> = OnceLock::new();

/// Decide once per run whether listings get icons.
pub fn init(on: bool) {
    let _ = ON.set(on);
}

pub fn on() -> bool {
    ON.get().copied().unwrap_or(false)
}

/// The coloured glyph and a space, or nothing with icons off.
pub fn of(entry: &Entry) -> String {
    if !on() {
        return String::new();
    }
    let (glyph, color) = glyph(entry);
    format!("{}{glyph}{} ", ansi::fg(color), ansi::RESET)
}

fn glyph(entry: &Entry) -> (char, u32) {
    let t = theme::get();
    let name = entry.name.to_ascii_lowercase();
    if entry.is_dir() {
        let glyph = match name.as_str() {
            ".git" => '\u{e5fb}',
            ".github" => '\u{e5fd}',
            "node_modules" => '\u{e5fa}',
            _ => '\u{f07b}',
        };
        return (glyph, t.blue);
    }
    if entry.meta.is_none() {
        return ('\u{f127}', t.red);
    }
    if entry.symlink {
        return ('\u{f0c1}', t.cyan);
    }
    let named = match name.as_str() {
        "cargo.toml" | "cargo.lock" => Some(('\u{e7a8}', t.orange)),
        "flake.nix" | "flake.lock" | "default.nix" | "shell.nix" => Some(('\u{f313}', t.blue)),
        "dockerfile" | "compose.yml" | "compose.yaml" | "docker-compose.yml" => {
            Some(('\u{f308}', t.blue))
        }
        "makefile" | "justfile" => Some(('\u{e779}', t.subtle)),
        "license" | "license.md" | "licence" | "copying" => Some(('\u{f02d}', t.yellow)),
        ".gitignore" | ".gitattributes" | ".gitmodules" => Some(('\u{f1d3}', t.orange)),
        ".envrc" | ".env" => Some(('\u{f462}', t.yellow)),
        _ => None,
    };
    if let Some(found) = named {
        return found;
    }
    let by_ext = match entry.extension().as_str() {
        "rs" => Some(('\u{e7a8}', t.orange)),
        "py" => Some(('\u{e606}', t.yellow)),
        "js" | "mjs" | "cjs" => Some(('\u{e74e}', t.yellow)),
        "ts" | "tsx" => Some(('\u{e628}', t.blue)),
        "jsx" => Some(('\u{e7ba}', t.cyan)),
        "go" => Some(('\u{e627}', t.cyan)),
        "c" | "h" => Some(('\u{e61e}', t.blue)),
        "cpp" | "cc" | "hpp" => Some(('\u{e61d}', t.blue)),
        "java" => Some(('\u{e738}', t.red)),
        "kt" => Some(('\u{e634}', t.purple)),
        "swift" => Some(('\u{e755}', t.orange)),
        "rb" => Some(('\u{e739}', t.red)),
        "php" => Some(('\u{e73d}', t.purple)),
        "lua" => Some(('\u{e620}', t.blue)),
        "zig" => Some(('\u{e6a9}', t.orange)),
        "nix" => Some(('\u{f313}', t.blue)),
        "hs" => Some(('\u{e777}', t.purple)),
        "ex" | "exs" => Some(('\u{e62d}', t.purple)),
        "sh" | "bash" | "zsh" | "fish" => Some(('\u{f489}', t.green)),
        "md" | "markdown" => Some(('\u{f48a}', t.fg)),
        "json" => Some(('\u{e60b}', t.yellow)),
        "toml" => Some(('\u{e6b2}', t.subtle)),
        "yaml" | "yml" => Some(('\u{e6a8}', t.subtle)),
        "html" => Some(('\u{e736}', t.orange)),
        "css" | "scss" => Some(('\u{e749}', t.blue)),
        "vue" => Some(('\u{e6a0}', t.green)),
        "svelte" => Some(('\u{e697}', t.orange)),
        "sql" => Some(('\u{e706}', t.subtle)),
        "lock" => Some(('\u{f023}', t.subtle)),
        "txt" | "log" => Some(('\u{f15c}', t.subtle)),
        _ => None,
    };
    if let Some(found) = by_ext {
        return found;
    }
    // The kind by name only: sniffing contents would open every file, and a
    // folder like /nix/store has tens of thousands.
    match Kind::by_extension(&entry.extension()) {
        Some(Kind::Image | Kind::Vector) => ('\u{f1c5}', t.yellow),
        Some(Kind::Video) => ('\u{f03d}', t.red),
        Some(Kind::Audio) => ('\u{f001}', t.cyan),
        Some(Kind::Pdf) => ('\u{f1c1}', t.red),
        Some(Kind::Archive) => ('\u{f410}', t.orange),
        Some(Kind::Code) => ('\u{f121}', t.subtle),
        Some(Kind::Prose) => ('\u{f15c}', t.subtle),
        _ if entry.is_exec() => ('\u{f489}', t.green),
        _ => ('\u{f15b}', t.subtle),
    }
}
