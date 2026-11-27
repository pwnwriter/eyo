<div align="center">

# eyo

**`ls`, `bat`, yazi, zoxide and direnv in one fast binary, with real previews of your files.**

[![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Edition 2024](https://img.shields.io/badge/edition-2024-orange)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Nix flake](https://img.shields.io/badge/nix-flake-5277C3?logo=nixos&logoColor=white)](#-nix)
[![Home Manager](https://img.shields.io/badge/home--manager-module-5277C3?logo=nixos&logoColor=white)](#home-manager)
[![Binary size](https://img.shields.io/badge/binary-8.4%20MB-success)](#-fast)
[![Kitty graphics](https://img.shields.io/badge/kitty-graphics%20protocol-blueviolet)](https://sw.kovidgoyal.net/kitty/graphics-protocol/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[Commands](#-commands) · [Setup](#-one-line-setup) · [File manager](#-file-manager-eyo-open) ·
[Viewer](#-viewer-eyo-filers) · [Drag and drop](#drag-and-drop) · [Jump](#-jump-eyo-jump) · [Tools](#-small-tools) · [direnv](#-direnv-and-nix-direnv-built-in) ·
[Agents](#-for-scripts-and-agents) · [Install](#-nix)

<img src="assets/manager.gif" alt="eyo open: moving through files with live previews, entering a folder, then switching between the Gallery, Icons, List and Columns views" width="860">

</div>

---

eyo draws actual thumbnails in your terminal: images, PDF pages, video frames, a minimap of your code, and folders that
show what's inside. It works in any terminal that speaks the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) (kitty, Ghostty, WezTerm, Konsole, Rex, …)
and falls back to clean text everywhere else.

```sh
nix run github:pwnwriter/lsx              # a Finder-style grid of the current folder
nix run github:pwnwriter/lsx -- open      # the file manager
```

<p align="center">
  <img src="assets/grid.png" alt="eyo: a grid with folder icons and real thumbnails of a video, photos, a PDF page, code and an archive" width="900">
</p>

## ✨ Commands

Plain `eyo` lists folders and prints files. Everything else is a subcommand with its own flags; `eyo <command> --help`
shows them.

| Command            | Instead of          | What you get                                                                    |
| :----------------- | :------------------ | :------------------------------------------------------------------------------ |
| `eyo`              | `ls`, eza           | A Finder-style grid of thumbnails                                               |
| `eyo -l`           | `ls -l`             | Icons with Size · Kind · Date Modified, zebra stripes, clickable names          |
| `eyo -G`           |                     | Grouped like Finder: Folders, Images, Documents, Code, Media, …                 |
| `eyo file.rs`      | `bat`, `less`       | Highlighted source with git change bars, in eyo's own reader when it's long     |
| `eyo look FILE…`   | Quick Look          | A big preview with a Get Info panel                                             |
| `eyo open`         | yazi, ranger        | A file manager with Finder-style previews, drag and drop (even over SSH), tabs  |
| `eyo jump`         | zoxide, z           | Jump to the folders you use most; imports zoxide's database on first use        |
| `eyo ports`        | btop, `lsof -i`     | What listens on each port: program, folder, CPU and memory; inspect, stop, kill |
| `eyo tree`         | `tree`, `eza -T`    | A tree with git state and sizes that skips what git ignores                     |
| `eyo du`           | `du`, dust, ncdu    | What takes the space, largest first, with bars, sized on every core             |
| `eyo stats`        | tokei, cloc         | Files, lines, blank lines and size per language                                 |
| `eyo hex FILE`     | hexyl, `xxd`        | A coloured hex dump that collapses repeated rows                                |
| `eyo env`          | direnv, nix-direnv  | `.envrc` loading with cached, GC-rooted Nix shells                              |
| `eyo --json`       | parsing `ls`        | One JSON object per file, with kind, size, line count, image size and git state |

<table>
<tr>
<td><img src="assets/list.png" alt="eyo -l: list view with icons, sizes, kinds and dates"></td>
<td><img src="assets/light.png" alt="eyo in a light terminal: the theme switches automatically"></td>
</tr>
<tr>
<td align="center"><code>eyo -l</code></td>
<td align="center">the same grid in a light terminal</td>
</tr>
</table>

> [!TIP]
> The theme follows your terminal's background colour automatically, light or dark. eyo asks the terminal in the same
> round trip it uses to detect graphics support, so it costs nothing extra. `--theme light|dark` overrides it.

## 🚀 One-line setup

```sh
eval "$(eyo init zsh)"      # in ~/.zshrc · bash: eyo init bash · fish: eyo init fish | source
```

That one line gives you:

| You type   | What happens                                                                 |
| :--------- | :--------------------------------------------------------------------------- |
| `cd proj`  | its `.envrc` loads (and unloads when you leave), and the visit is remembered  |
| `z proj`   | jump to the best match for `proj`, from anywhere                              |
| `zi`       | pick a folder from a list as you type                                        |
| `l`        | the file manager; quit with `q` and your shell is in the folder you were in   |

Rename or drop any of them: `eyo init zsh --cmd j --open y`, `--cmd none`, `--open none`, `--no-env`.

## 🗂 File manager: `eyo open`

Four views like Finder, switched from the toolbar or with `v`: **Icons**, a **List** you sort by tapping a column
header, **Columns** (the parent folder, this one and a preview) and a **Gallery** of big previews over a filmstrip. The
preview is **Finder-style**: a large thumbnail for images, PDFs and video, a card
with the highlighted code or a folder's contents, then the name, the kind and an Information table. Archives show what's
inside **without unpacking** (zip, tar, `.tar.gz` `.xz` `.zst` `.bz2`).

<p align="center">
  <img src="assets/views.png" alt="The four views of eyo open: Columns, Gallery, Icons and List" width="900">
</p>

<p align="center">
  <img src="assets/manager.png" alt="eyo open: the file list beside a large image preview and a Get Info panel" width="900">
</p>

- **Instant.** Previews are built in the background and cached, the items around the cursor ahead of time, and a held
  key moves the cursor at full speed: frames never queue up behind it.
- **A toolbar you can tap**: back and forward, the path, the four views, sort, search and Select. On a phone-sized
  terminal the buttons move to a dock along the bottom, big enough for a thumb and clear of the screen's top edge (the
  system keeps that for its own gestures). The views shrink to one column, and Select turns taps into marks with Copy,
  Cut, Paste, Rename and Trash buttons. The status bar shows free disk space, and Paste is one tap away.
<p align="center">
  <img src="assets/phone.png" alt="eyo open on a phone-sized terminal: Columns with the dock along the bottom, the Gallery, a selection with Copy, Cut and Trash buttons, and the reader with five lines selected" width="820">
</p>

- **Mouse and touch.** Click to select, then click the selected item again to open it. That makes a double-click work,
  and so does a second tap on a phone terminal (Termux, Blink). Breadcrumbs and tabs are clickable, and a middle click
  opens a folder in a new tab.
- **Tabs**, like a browser: `t` opens one, `1`–`9` jump, `Ctrl-w` closes.
- **Copy here, paste in another eyo.** The clipboard is shared between running sessions, like yazi's.
- **Archives are folders.** Enter a zip or tarball and browse it with thumbnails; `e` extracts it.
- **Drag and drop, even over SSH.** See [below](#drag-and-drop).
- **`eyo open proj`** opens `proj` here, or, if there's none, the folder `z proj` would take you to.
- **Survives terminal restarts** in terminals that support the
  [Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume) (OSC 7577, for example Rex).

### Drag and drop

Drag files out of `eyo open` and drop them anywhere: a browser upload, an AI agent's chat, Finder, another `eyo`. Drop
files onto `eyo open` and they're copied into the folder under the pointer (or the folder you're in), with the target
lit up while you hover.

- **Works over SSH.** Run `eyo open` on a server, drag a file onto your local AI agent or desktop, and the terminal
  pulls the bytes through the SSH connection. Drop a local file onto the remote `eyo` and it lands on the server.
  Folders come along with everything inside.
- **Between two eyos**, in different windows or tabs: drag from one, drop in the other.
- **Marked items travel together**: mark with `Space`, then drag any of them.
- A quick click still opens; pressing and moving starts the drag.

Uses kitty's [drag and drop protocol](https://sw.kovidgoyal.net/kitty/dnd-protocol/) (kitty 0.47 and newer). In other
terminals, dropping files onto eyo still works: the terminal pastes their paths and eyo offers to copy them in.

<details>
<summary><b>All keys</b></summary>

| Keys                  | Action                                                          |
| :-------------------- | :-------------------------------------------------------------- |
| `j` `k` `↑` `↓`       | move                                                            |
| `l` `→` `Enter`       | open: enter a folder or archive, read text, launch the rest     |
| `h` `←` `Backspace`   | up (from an archive's top level, back out of it)                |
| `g` `G` · `^d` `^u`   | top, bottom · half page                                         |
| `v`                   | next view: Icons, List, Columns, Gallery                        |
| `H` `L` · `Alt-←` `→` | back, forward                                                   |
| `/` `Esc`             | filter as you type, clear                                       |
| `.` `s` `S`           | hidden files, cycle sort, reverse                               |
| `Space` `^a`          | mark, mark all                                                  |
| `y` `x` `p`           | copy, cut, paste (works across eyo sessions)                    |
| `r` `a` `d`           | rename, create (end with `/` for a folder), move to Trash       |
| `e`                   | extract an archive next to itself                               |
| `E` `o`               | edit in `$EDITOR`, open with the default app                    |
| `c`                   | copy paths to the system clipboard (OSC 52)                     |
| `t` `^w`              | new tab (in the selected folder), close tab                     |
| `1`…`9` `[` `]` `Tab` | jump to a tab, previous, next                                   |
| `q` `Q`               | quit and cd there, quit without cd                              |

| Mouse                     | Action                            |
| :------------------------ | :-------------------------------- |
| click · click again       | select · open                     |
| right-click               | mark                              |
| wheel or swipe            | scroll                            |
| breadcrumb · tab          | jump there · switch to it         |
| middle-click              | open in a new tab, or close a tab |
| toolbar · column header   | views, back, sort, search, Select · sort by that column |
| Select, then tap          | mark items; act on them with the buttons at the bottom   |

</details>

<details>
<summary><b>Clicking names in plain <code>eyo</code> output</b></summary>

In the `eyo` grid and `eyo -l`, every name is a hyperlink to its file. In kitty, add this to
`~/.config/kitty/open-actions.conf` and clicking a folder opens it in a new kitty tab running `eyo open`:

```
protocol file
mime inode/directory
action launch --type=tab --cwd=$FILE_PATH eyo open
```

</details>

## 📖 Viewer: `eyo file.rs`

eyo's own reader, not `less`. It has padding on every side, highlighting with bat's grammars and themes, git change
bars, wrapped long lines and search. Highlighting only covers what you've scrolled to, so huge files open instantly.

<p align="center">
  <img src="assets/viewer.png" alt="eyo viewer.rs: highlighted Rust in eyo's own full-screen reader" width="860">
</p>

**Copying is one gesture.** Drag over lines and they're on your clipboard when you let go: the code exactly, without
line numbers or change bars. Drag past the top or bottom edge and it keeps scrolling while you hold. Click a line,
shift-click another to take everything between, `J` `K` to grow a selection, `y` to copy it again, `Y` for the whole
file. It works over SSH too (OSC 52).

**On a phone**, where a finger drag scrolls instead: tap a line, tap another to select everything between (tap inside
the selection to clear it), then tap **Copy**. **Copy all** takes the whole file. To use the phone's own long-press
selection, tap **# Plain** (or press `#`) first: line numbers and margins disappear, so only the text gets copied.

`j` `k` scroll · `Space` `b` page · `g` `G` top/bottom · `/` search, `n` `N` next/previous · `o` `e` edit at the line you're reading · `Tab` next
file · `q` close

Files that fit on screen are printed inline; `--paging always|never` overrides that. In a pipe, `eyo file` prints the
raw bytes, exactly like `cat`.

## 🧭 Jump: `eyo jump`

zoxide's ranking and matching, so your habits carry over, and **your zoxide history comes with you**: the first time
eyo jumps it imports zoxide's database (or z's).

```sh
z proj          # the best match: words in order, the last one in the folder's name
z pr src        # ~/code/project/src
z dwnl          # abbreviations work when nothing matches exactly: ~/Downloads
z donwloads     # and so do small typos
zi              # pick from a list, filtering as you type
eyo jump -l pr  # every match with its score
eyo jump --json # for scripts
eyo jump forget ~/old/project
```

Faster than zoxide, measured over 300+ runs each:

| Operation                    |    zoxide |     eyo |
| :--------------------------- | --------: | ------: |
| jump (`z proj`)              |    4.9 ms |  4.4 ms |
| count a visit                |    4.7 ms |  3.9 ms |
| on every `cd`, with direnv   | 2 programs | 1 program, 4.2 ms |

- **One process per `cd`.** eyo's shell hook loads the `.envrc` and counts the visit in the same run; zoxide plus
  direnv start two programs.
- **Visits never rewrite the database.** It's an append-only log: a visit is a single write, so concurrent shells never
  lose each other's history. It's compacted once it grows.
- `EYO_JUMP_EXCLUDE=~/tmp/*:/mnt/*` keeps folders out (`$HOME` is left out by default).

## 🔌 Ports: `eyo ports`

What's listening on every port, live, laid out like btop: the program behind each port, the folder it runs in with
its git branch, CPU over time, memory, connected clients, and buttons to stop it.

```sh
eyo ports              # the live view
eyo ports 3000         # just :3000
eyo ports 3000 --kill  # stop whatever holds :3000 (--force for SIGKILL)
eyo ports --list       # a table, also what you get in a pipe
eyo ports --json | jq -r 'select(.public) | "\(.port) \(.program)"'
```

- **Who and where.** Each port shows its program, PID, user, uptime and folder (`node · ~/work/site (main)`), not just
  a number. Ports open to the network are orange; ones only this machine can reach are green.
- **Inspect** (`Enter`, or tap a row twice): the full command, every connection, open files, and the environment, with
  its values hidden until you press `v`.
- **Act on it:** `x` stops (SIGTERM, after asking), `X` kills (SIGKILL), `p` pauses or resumes, `o` opens it in the
  browser, `c` copies its URL, `f` browses its folder in `eyo open`.
- **Find and sort:** `/` filters by port, program, command, folder or user; `s` or a column header sorts; `Tab` shows
  TCP, UDP or both; `space` freezes updates; `+` and `-` change how often it refreshes.
- **On a phone** the columns shrink to what matters and the actions become a dock of thumb-sized buttons.
- Ports owned by other users appear without a program; `sudo eyo ports` shows and manages them. Linux reads `/proc`
  directly; macOS uses `lsof` and `ps`.

## 🧰 Small tools

The little things you reach for every day, in the same binary, with the same theme.

```sh
eyo tree -L 2 src     # tree, two levels deep (-a: include ignored and hidden files)
eyo du ~/Downloads    # what takes the space
eyo stats             # lines of code per language
eyo hex app.bin       # hex dump
```

<table>
<tr>
<td width="40%" align="center"><img src="assets/tree.png" alt="eyo tree: a tree with git marks and sizes"></td>
<td width="60%" align="center"><img src="assets/du.png" alt="eyo du: disk usage with bars, largest first"></td>
</tr>
<tr>
<td align="center"><code>eyo tree</code></td>
<td align="center"><code>eyo du</code></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/stats.png" alt="eyo stats: lines of code per language" width="760"><br><code>eyo stats</code></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/hex.png" alt="eyo hex: a coloured hex dump" width="720"><br><code>eyo hex</code></td>
</tr>
</table>

- **`tree`** marks git changes (`M` modified, `?` new, `•` a folder with changes inside), and every name is a clickable
  link.
- **`du`** counts real disk usage like `du`, without following symlinks, sizing subfolders in parallel.
- **`stats`** recognises languages with the same grammars as the viewer and skips binary files.
- **`hex`** colours bytes by kind (null, printable, whitespace, control, high), like hexyl.
- All four respect `.gitignore` where it makes sense, and print plain text in a pipe.

## 🌱 direnv and nix-direnv, built in

`eyo init` sets this up; on its own it's `eval "$(eyo env hook zsh)"`.

Your `.envrc` files keep working, and **folders you already allowed in direnv stay allowed**: eyo records approvals the
same way direnv does and reads direnv's list too.

| Command          | What it does                                                                |
| :--------------- | :-------------------------------------------------------------------------- |
| `eyo env allow`  | approve the `.envrc` here; with only a `flake.nix`, write `use flake` first |
| `eyo env deny`   | block it again (editing an `.envrc` also blocks it until re-approved)       |
| `eyo env reload` | rebuild cached Nix shells and reload                                        |

- **`use flake` and `use nix` work like nix-direnv.** The dev shell is built once, protected from
  `nix-collect-garbage`, and reused until `flake.nix`, `flake.lock` or `devshell.toml` change. A new shell loads it in
  about **0.1 s** without evaluating Nix. If a rebuild fails, you keep the previous environment.
- **A prompt where nothing changed costs a few milliseconds** and prints nothing.
- **Leaving the folder** puts every variable back exactly as it was. Anything an `.envrc` prints goes to stderr, so it
  can't break your shell.

<details>
<summary><b>Supported stdlib</b></summary>

`use flake`, `use nix`, `PATH_add`, `path_add`, `MANPATH_add`, `dotenv`, `dotenv_if_exists`, `watch_file`,
`source_env`, `source_env_if_exists`, `source_up`, `source_up_if_exists`, `env_vars_required`, `strict_env`,
`unstrict_env`, `has`, `expand_path`, `log_status`, `log_error`.

</details>

## 🤖 For scripts and agents

```sh
eyo --json src | jq -r 'select(.git == "modified") | .path'       # changed files
eyo --json -a . | jq -r 'select(.kind == "image") | "\(.name) \(.width)x\(.height)"'
eyo jump --json proj | jq -r .path                               # frecent folders
```

- **`--json`** prints one object per file: path, kind, description, size, item count, modified time, line count,
  image size, git state and tags.
- **Clean pipes.** Piped output never contains escape sequences: `eyo -l | cat` stays aligned.
- **Helpful errors.** `eyo: srx: no such file or directory (did you mean src?)`. Exit codes are 0 for success, 1 for
  unreadable paths or no match, 2 for usage errors.
- **Self-describing.** `eyo schema` lists every command, flag, exit code, JSON field and environment variable.
- **Never hangs.** `TERM=dumb`, `CI` or `EYO_GRAPHICS=never` skip the terminal check entirely.
- **A ready-made skill.** [`skills/eyo/SKILL.md`](skills/eyo/SKILL.md) teaches Claude Code to use eyo, and
  [`AGENTS.md`](AGENTS.md) is for agents working on this repo.

## ⚡ Fast

Measured on a folder with 3,200 entries, release build:

| Command                          |   Time |
| :------------------------------- | -----: |
| `eyo` (names, piped)             |  44 ms |
| `eyo -l`                         |  96 ms |
| `eyo --json`                     | 124 ms |
| `eyo` grid, thumbnails cached    | 141 ms |
| `eyo` grid in this repo          |   9 ms |
| shell hook, nothing changed      |  ~4 ms |

- **One terminal round trip** detects graphics support, file transfer and the background colour.
- **Every core** renders thumbnails in parallel, and they're cached on disk. Your terminal reads the cached PNGs **by
  path**, so the image data never travels through the terminal connection.
- **Only what changed is redrawn** in `eyo open`: moving the cursor re-sends just the preview.
- **Starts like a C program.** The release binary is linked at a fixed address, so the loader has nothing to relocate:
  half a millisecond off every run, and every prompt.

## ❄️ Nix

```sh
nix run github:pwnwriter/lsx -- open    # try it
nix profile install github:pwnwriter/lsx
nix develop                            # Rust ≥ 1.100, rust-analyzer, clippy, nextest
```

| Package   | Includes                                                                  | Closure |
| :-------- | :------------------------------------------------------------------------ | ------: |
| `default` | eyo, completions, agent skill, PDF and video previewers (poppler, ffmpeg) |  365 MB |
| `minimal` | eyo, completions, agent skill; PDFs and videos get icons, not thumbnails  |   57 MB |

### Home Manager

```nix
{
  inputs.eyo.url = "github:pwnwriter/lsx";

  # in your Home Manager config
  imports = [ inputs.eyo.homeModules.default ];

  programs.eyo = {
    enable = true;
    envHook = true;       # replaces direnv + nix-direnv (default)
    jumpCommand = "z";    # z and zi, replacing zoxide (default; null to skip)
    cdFunction = "l";     # eyo open that cds on quit (default; null to skip)
    lsAliases = false;    # ls -> eyo, ll -> eyo -l
    agentSkill = false;   # ~/.claude/skills/eyo for Claude Code
  };

  programs.direnv.enable = false;  # eyo takes over; you get a warning if both are on
  programs.zoxide.enable = false;
}
```

Shell integration follows Home Manager's usual `enableBashIntegration`, `enableZshIntegration` and
`enableFishIntegration` switches.

### NixOS

```nix
imports = [ inputs.eyo.nixosModules.default ];
programs.eyo.enable = true;   # same options as above, except agentSkill
```

### Overlay

```nix
nixpkgs.overlays = [ inputs.eyo.overlays.default ];   # gives you pkgs.eyo
```

<details>
<summary><b>Without Nix</b></summary>

```sh
cargo install --git https://github.com/pwnwriter/lsx    # needs Rust ≥ 1.100
eyo completions zsh > ~/.zfunc/_eyo                     # or bash, fish
```

For PDF and video thumbnails, install `poppler-utils` (`pdftoppm`) and `ffmpegthumbnailer`.

</details>

## License

[MIT](LICENSE)
