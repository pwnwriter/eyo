# lx

A replacement for `ls`, `bat` and yazi, with real previews. It works in any terminal that speaks the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) (kitty, Ghostty, WezTerm, Konsole, …).

| Command          | Replaces | What you get                                                                |
| ---------------- | -------- | --------------------------------------------------------------------------- |
| `lx`             | `ls`     | A Finder-style grid of thumbnails                                           |
| `lx -l`          | `ls -l`  | List view: icons, Size · Kind · Date Modified, zebra stripes                |
| `lx -G`          |          | Grouped by kind: Folders, Images, Documents, Code, Media, …                 |
| `lx file.rs`     | `bat`    | Highlighted source with git change bars, in lx's own viewer when it's long  |
| `lx -p FILE…`    |          | Quick Look: a big preview and a Get Info panel                              |
| `lx -i`          | yazi     | A file manager with live previews, mouse support and file operations        |
| `lx --hook zsh`  | direnv, nix-direnv | Loads `.envrc` per folder, with cached, GC-rooted Nix shells     |

## File manager: `lx -i`

A list with live thumbnails, beside a large preview of whatever is selected: images, video frames, highlighted code,
folder contents, **archive contents without unpacking** (zip, tar, .tar.gz/.xz/.zst/.bz2), and Get Info.

| Keys                    | Action                                                         |
| ----------------------- | -------------------------------------------------------------- |
| `j` `k` `↑` `↓`         | move                                                           |
| `l` `→` `Enter`         | open: enter a folder or **archive**, read text, launch the rest |
| `h` `←` `Backspace`     | up (from an archive's top level, back out of it)               |
| `g` `G`, `^d` `^u`      | top, bottom, half page                                         |
| `v`                     | toggle list and grid view                                      |
| `/` `Esc`               | filter as you type, clear                                      |
| `.`  `s`  `S`           | hidden files, cycle sort, reverse                              |
| `Space` `^a`            | mark, mark all                                                 |
| `y` `x` `p`             | copy, cut, paste: **works across lx sessions**                 |
| `r` `a` `d`             | rename, create (end with `/` for a folder), move to Trash      |
| `e`                     | extract an archive next to itself                              |
| `E`  `o`                | edit in `$EDITOR`, open with the default app                   |
| `c`                     | copy paths to the system clipboard (OSC 52)                    |
| `t` `^w`                | new tab (in the selected folder), close tab                    |
| `1`…`9` `[` `]` `Tab`   | jump to a tab, previous, next                                  |
| `q` `Q`                 | quit (and cd there), quit without cd                           |

The mouse and touch screens work too. Click to select, and **click the selected item again to open it**, so a double-click
opens things and so does a second tap on a phone terminal (Termux, Blink, …). Right-click marks, the wheel (or a swipe)
scrolls, clicking a breadcrumb jumps to that folder, and clicking a tab switches to it. A middle click opens a folder or
breadcrumb in a new tab, or closes a tab. Resizing redraws cleanly at the new size.

**cd on quit.** Add this to your shell config, then use `l` instead of `lx -i`:

```sh
l() { local f="$(mktemp)"; lx -i --cwd-file="$f" "$@"; [ -s "$f" ] && cd -- "$(cat "$f")"; rm -f "$f"; }
```

**Survives terminal restarts.** In a terminal that supports the
[Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume) (OSC 7577, for example Rex),
`lx -i` keeps the terminal told how to reopen it in the folder you are in. After a restart the terminal can bring it
back there. Quitting with `q` withdraws this. lx only does this when the terminal provides `OSC7577_TOKEN`, and it
removes the token from its own environment so programs it launches never see it.

**Clickable `lx` output.** In the `lx` grid and `lx -l`, every name is a hyperlink to its file. In kitty, add this to
`~/.config/kitty/open-actions.conf` and clicking a folder opens it in a new kitty tab, running `lx -i`:

```
protocol file
mime inode/directory
action launch --type=tab --cwd=$FILE_PATH lx -i
```

## Viewer: `lx file.rs`

lx's own reader, not `less`. It has padding on every side, highlighting with bat's grammars and themes (syntect), git
change bars, wrapped long lines, and search.

`j` `k` scroll · `Space` `b` page · `g` `G` top/bottom · `/` search, `n` `N` next/previous match · `e` edit ·
`Tab` next file · `q` close.

Files that fit on screen are printed inline. `--paging always|never` overrides that. Piped output (`lx f | grep`)
is the file's raw bytes, like `bat`.

## direnv and nix-direnv, built in

Replace `eval "$(direnv hook zsh)"` in your shell config with:

```sh
eval "$(lx --hook zsh)"     # or bash; fish: lx --hook fish | source
```

Your `.envrc` files keep working. lx ships the parts of direnv's stdlib that people use: `use flake`, `use nix`,
`PATH_add`, `path_add`, `dotenv`, `dotenv_if_exists`, `watch_file`, `source_env`, `source_up`, `env_vars_required`,
`strict_env`, `has`, `log_status`. Folders you already allowed in direnv stay allowed, because lx records approvals the
same way direnv does and reads direnv's list too.

- `lx --allow` approves the `.envrc` here. In a folder with a `flake.nix` and no `.envrc`, it writes `use flake` first.
- `lx --deny` blocks it again. Editing an `.envrc` blocks it until you approve it again, like direnv.
- `lx --reload` rebuilds cached Nix shells and reloads.
- **`use flake` and `use nix` work like nix-direnv.** The dev shell is built once, linked from lx's cache so
  `nix-collect-garbage` keeps it, and reused until `flake.nix`, `flake.lock` or `devshell.toml` change. A new shell
  loads it in about 0.1 s without evaluating Nix. If a rebuild fails, the previous environment stays.
- **Each prompt costs a few milliseconds.** When nothing changed, the hook only checks file timestamps and prints
  nothing.
- Leaving the folder puts every variable back exactly as it was. Anything an `.envrc` prints goes to stderr, so it
  never breaks your shell.

## For scripts and agents

- `lx --json PATH…` prints one JSON object per entry (NDJSON): kind, size, item count, line count, image size, git state, tags and more. It runs in parallel and never waits on the terminal.
- Piped output never contains escape sequences: `lx -l | cat` stays aligned, and `lx file` in a pipe is the raw bytes.
- Exit codes are 0 for success, 1 for unreadable paths and 2 for usage errors. Messages suggest a fix: `lx: srx: no such file or directory (did you mean src?)`.
- `lx --help-json` describes every flag, exit code, JSON field and environment variable.
- `TERM=dumb`, `CI` or `LX_GRAPHICS=never` skip the terminal probe entirely.
- [`skills/lx/SKILL.md`](skills/lx/SKILL.md) is a ready-made skill: copy it to `~/.claude/skills/lx/` and Claude Code knows how to use lx. [`AGENTS.md`](AGENTS.md) is for agents working on this repo.

## Look

The theme follows your terminal's background colour, which lx reads with an OSC 11 query in the same round trip as the
graphics probe; `--theme light|dark` overrides it. Freedesktop tags (`user.xdg.tags`) show as Finder-coloured dots.

## Fast

- One terminal round trip detects graphics support, file transfer and the background colour
- Thumbnails render in parallel on every core, and the terminal is handed cached PNGs **by path**: 200 files take
  ~0.18 s cold and ~0.01 s warm
- The viewer highlights lazily, only as far as you've scrolled, so huge files open instantly

## Nix

```sh
nix run github:pwnwriter/lsx -- -i   # try it
nix develop                         # Rust stable (≥ 1.100) + rust-analyzer, clippy, nextest, previewers
```

The package includes the PDF and video previewers, bash/zsh/fish completions, and the agent skill.

**Home Manager**

```nix
{
  inputs.lx.url = "github:pwnwriter/lsx";

  # in your Home Manager config:
  imports = [ inputs.lx.homeModules.default ];
  programs.lx = {
    enable = true;
    envHook = true;       # replaces direnv + nix-direnv (default)
    cdFunction = "l";     # `l` opens lx -i and cds on quit (default; null to skip)
    lsAliases = false;    # ls -> lx, ll -> lx -l
    agentSkill = false;   # ~/.claude/skills/lx for Claude Code
  };
  programs.direnv.enable = false;   # lx takes over; you get a warning if both are on
}
```

Shell integration follows Home Manager's usual `enableBashIntegration`, `enableZshIntegration` and
`enableFishIntegration` options.

**NixOS**: `imports = [ inputs.lx.nixosModules.default ];` with the same `programs.lx` options (except `agentSkill`),
applied to every user's interactive bash, zsh and fish.

**Overlay**: `nixpkgs.overlays = [ inputs.lx.overlays.default ];` gives you `pkgs.lx`.

Without Nix: `lx --completions zsh > ~/.zfunc/_lx` (or bash, fish).
