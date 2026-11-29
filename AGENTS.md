# Working on eyo

Rust 2024, stable ≥ 1.100. `nix develop` gives the toolchain plus clippy, nextest and the optional previewers.

```sh
cargo test                       # unit tests; all must pass
cargo clippy --all-targets       # must be warning-free
cargo fmt                        # rustfmt.toml: max_width 100, small heuristics Max
nix build                        # the flake must keep building (git add new files first)
```

## Layout

- `main.rs` dispatches to `app::run`, which runs a subcommand or, by default, probes the terminal once and picks a view.
- `nix/`: the Home Manager and NixOS modules, and `bin.nix`, the prebuilt release package they install by default; the release workflow rewrites `release.json` with each tag's hashes.
- `build.rs`: links release builds without PIE, so startup has nothing to relocate.
- `cli.rs`: the default `ls` flags and the subcommands (clap derive), and `schema()` behind `eyo schema`. Keep `schema()` in sync when adding commands, JSON fields or environment variables.
- `init.rs`: `eyo init <shell>`: one hook (env loading plus jump visits), history recording, the Ctrl+R binding, and the `z`, `zi` and cd-on-exit functions.
- `ports/`: `eyo ports`: sockets and processes from `/proc` (or `lsof` and `ps`) in `sys.rs`, merging and the list, JSON and kill output in `mod.rs`, the live btop-style view in `screen.rs`.
- `media.rs`: pictures and PDFs full screen inside the terminal (`eyo open` hands them here): background renders, kitty placements cropped per page, a dock on phones. PDFs go through poppler when it is installed, else `render/pdf.rs` (hayro, pure Rust).
- `video.rs`: videos in the terminal: ffmpeg decodes frames scaled to fit, sent as raw pixels under two alternating image ids; late frames are dropped; ffplay plays the sound.
- `history/`: the Ctrl+R picker: the command log the shell hook appends to, syncing from the shell's own history file (zsh, bash, fish) each time it opens, matching (`mod.rs`), and the inline picker (`pick.rs`).
- `jump/`: frecent folders like zoxide: an append-only log (`mod.rs`), the inline picker (`pick.rs`), importing zoxide and z (`import.rs`).
- `fs/`: entries, kinds, sorting, the thumbnail cache, git (`marks` for line bars, `status` for JSON), archives, `explain` for error messages.
- `term/`: geometry, the one-round-trip probe (graphics support plus the terminal's background, text and 16 palette colours, which `ui/theme.rs` builds the theme from), `tty_path` (the real device, since macOS can't poll `/dev/tty`), kitty graphics, the alternate screen, `Plain` (strips escapes for pipes), OSC 7577 `Resume`, and `input`: the file manager's own key, mouse, paste and OSC 72 parser (crossterm would turn OSC 72 into key presses), plus `FollowTheme`: full screens turn on mode 2031, and when the desktop flips light or dark they re-ask the colours and swap the theme (`theme::switch`).
- `render/`: thumbnails drawn with tiny-skia, plus syntect highlighting.
- `ui/`: the theme and its ANSI colours, formatting, `icons` (Nerd Font glyphs for text listings, by name only, never opening files), and `button`: one look for everything clickable, lit up under the pointer (every screen turns on pointer motion, 1003, and redraws only when the pointer crosses a button).
- The default `eyo` is a one-level tree of icons and names, side by side with `-C` (`view/tree.rs`, text only); the thumbnail grid is `-g`.
- `view/`: grid, list, Quick Look, cat, plain and json output, plus the small tools: `tree`, `du`, `stats`, `hex`.
- `fs/walk.rs`: the `.gitignore`-aware walker (the `ignore` crate) that tree and stats share.
- `env/`: the built-in direnv: shell hooks, `.envrc` loading and diffing (`mod.rs`), approvals (`allow.rs`), cached Nix shells (`nix.rs`), and the bash stdlib (`stdlib.sh`).
- `stdin.rs`: `cmd | eyo` and `eyo -`: stdin spooled to a temp file named for its magic bytes; full-screen views read keys from `/dev/tty` when stdin is a pipe.
- `viewer.rs`: the full-screen reader. `tui/`: the `eyo open` file manager (state, tabs, keys, mouse, draw, background previews, ops, and `dnd`: drag and drop over kitty's OSC 72 protocol, local and over SSH).

## Conventions

- Small modules and few comments. A doc comment says why, not what.
- Parallel work goes through rayon; the main thread writes output in order.
- Never block on the terminal without a deadline. Never print escape sequences into a pipe (`Plain` handles this for views).
- Errors that reach users go through `fs::explain`.
- No commits unless asked.
