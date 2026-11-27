<div align="center">

# lx

**`ls`, `bat`, yazi and direnv in one fast binary, with real previews of your files.**

[![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Edition 2024](https://img.shields.io/badge/edition-2024-orange)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Nix flake](https://img.shields.io/badge/nix-flake-5277C3?logo=nixos&logoColor=white)](#-nix)
[![Home Manager](https://img.shields.io/badge/home--manager-module-5277C3?logo=nixos&logoColor=white)](#home-manager)
[![Binary size](https://img.shields.io/badge/binary-9%20MB-success)](#-fast)
[![Kitty graphics](https://img.shields.io/badge/kitty-graphics%20protocol-blueviolet)](https://sw.kovidgoyal.net/kitty/graphics-protocol/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[Features](#-what-it-replaces) · [File manager](#-file-manager-lx--i) · [Viewer](#-viewer-lx-filers) ·
[Tools](#-small-tools) · [direnv](#-direnv-and-nix-direnv-built-in) · [Agents](#-for-scripts-and-agents) · [Install](#-nix)

<img src="assets/manager.gif" alt="lx -i: moving through files with live previews, entering a folder, switching to the grid" width="860">

</div>

---

lx draws actual thumbnails in your terminal: images, PDF pages, video frames, a minimap of your code, and folders that
show what's inside. It works in any terminal that speaks the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/) (kitty, Ghostty, WezTerm, Konsole, Rex, …)
and falls back to clean text everywhere else.

```sh
nix run github:pwnwriter/lsx            # a Finder-style grid of the current folder
nix run github:pwnwriter/lsx -- -i      # the file manager
```

<p align="center">
  <img src="assets/grid.png" alt="lx: a grid with folder icons and real thumbnails of a video, photos, a PDF page, code and an archive" width="900">
</p>

## ✨ What it replaces

| Command         | Instead of             | What you get                                                                   |
| :-------------- | :--------------------- | :----------------------------------------------------------------------------- |
| `lx`            | `ls`, eza              | A Finder-style grid of thumbnails                                              |
| `lx -l`         | `ls -l`                | Icons with Size · Kind · Date Modified, zebra stripes, clickable names         |
| `lx -G`         |                        | Grouped like Finder: Folders, Images, Documents, Code, Media, …                |
| `lx file.rs`    | `bat`, `less`          | Highlighted source with git change bars, in lx's own viewer when it's long     |
| `lx -p FILE…`   | Quick Look             | A big preview with a Get Info panel                                            |
| `lx -i`         | yazi, ranger           | A file manager with live previews, tabs, mouse and touch, archives, file ops   |
| `lx -T`         | `tree`, `eza -T`       | A tree with git state and sizes that skips what git ignores                    |
| `lx --du`       | `du`, dust, ncdu       | What takes the space, largest first, with bars, sized on every core            |
| `lx --stats`    | tokei, cloc            | Files, lines, blank lines and size per language                                |
| `lx --hex FILE` | hexyl, `xxd`           | A coloured hex dump that collapses repeated rows                               |
| `lx --hook zsh` | direnv, nix-direnv     | `.envrc` loading with cached, GC-rooted Nix shells                             |
| `lx --json`     | parsing `ls`           | One JSON object per file, with kind, size, line count, image size and git state |

<table>
<tr>
<td><img src="assets/list.png" alt="lx -l: list view with icons, sizes, kinds and dates"></td>
<td><img src="assets/light.png" alt="lx in a light terminal: the theme switches automatically"></td>
</tr>
<tr>
<td align="center"><code>lx -l</code></td>
<td align="center">the same grid in a light terminal</td>
</tr>
</table>

> [!TIP]
> The theme follows your terminal's background colour automatically, light or dark. lx asks the terminal in the same
> round trip it uses to detect graphics support, so it costs nothing extra. `--theme light|dark` overrides it.

## 🗂 File manager: `lx -i`

A list with live thumbnails beside a large preview of whatever is selected: images, video frames, highlighted code,
folder contents, **archive contents without unpacking** (zip, tar, `.tar.gz` `.xz` `.zst` `.bz2`) and Get Info.

<p align="center">
  <img src="assets/manager.png" alt="lx -i: the file list beside a large image preview and a Get Info panel" width="900">
</p>

- **Mouse and touch.** Click to select, then click the selected item again to open it. That makes a double-click work,
  and so does a second tap on a phone terminal (Termux, Blink). Breadcrumbs and tabs are clickable, and a middle click
  opens a folder in a new tab.
- **Tabs**, like a browser: `t` opens one, `1`–`9` jump, `Ctrl-w` closes.
- **Copy here, paste in another lx.** The clipboard is shared between running sessions, like yazi's.
- **Archives are folders.** Enter a zip or tarball and browse it with thumbnails; `e` extracts it.
- **Resizing** waits for you to stop dragging, then redraws once.
- **Survives terminal restarts** in terminals that support the
  [Program Resume Protocol](https://www.superlogical.com/rex/docs/build/program-resume) (OSC 7577, for example Rex).

<details>
<summary><b>All keys</b></summary>

| Keys                  | Action                                                          |
| :-------------------- | :-------------------------------------------------------------- |
| `j` `k` `↑` `↓`       | move                                                            |
| `l` `→` `Enter`       | open: enter a folder or archive, read text, launch the rest     |
| `h` `←` `Backspace`   | up (from an archive's top level, back out of it)                |
| `g` `G` · `^d` `^u`   | top, bottom · half page                                         |
| `v`                   | toggle list and grid view                                       |
| `/` `Esc`             | filter as you type, clear                                       |
| `.` `s` `S`           | hidden files, cycle sort, reverse                               |
| `Space` `^a`          | mark, mark all                                                  |
| `y` `x` `p`           | copy, cut, paste (works across lx sessions)                     |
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

</details>

> [!NOTE]
> **cd on quit.** Use `l` instead of `lx -i` and your shell lands in the folder you were in. The Nix modules set this
> up for you. By hand, add:
>
> ```sh
> l() { local f="$(mktemp)"; lx -i --cwd-file="$f" "$@"; [ -s "$f" ] && cd -- "$(cat "$f")"; rm -f "$f"; }
> ```

<details>
<summary><b>Clicking names in plain <code>lx</code> output</b></summary>

In the `lx` grid and `lx -l`, every name is a hyperlink to its file. In kitty, add this to
`~/.config/kitty/open-actions.conf` and clicking a folder opens it in a new kitty tab running `lx -i`:

```
protocol file
mime inode/directory
action launch --type=tab --cwd=$FILE_PATH lx -i
```

</details>

## 📖 Viewer: `lx file.rs`

lx's own reader, not `less`. It has padding on every side, highlighting with bat's grammars and themes, git change
bars, wrapped long lines and search. Highlighting only covers what you've scrolled to, so huge files open instantly.

<p align="center">
  <img src="assets/viewer.png" alt="lx viewer.rs: highlighted Rust in lx's own full-screen reader" width="860">
</p>

`j` `k` scroll · `Space` `b` page · `g` `G` top/bottom · `/` search, `n` `N` next/previous · `e` edit · `Tab` next
file · `q` close

Files that fit on screen are printed inline; `--paging always|never` overrides that. In a pipe, `lx file` prints the
raw bytes, exactly like `cat`.

## 🧰 Small tools

The little things you reach for every day, in the same binary, with the same theme.

```sh
lx -T -L 2 src     # tree, two levels deep (-a: include ignored and hidden files)
lx --du ~/Downloads  # what takes the space
lx --stats         # lines of code per language
lx --hex app.bin   # hex dump
```

<table>
<tr>
<td width="40%" align="center"><img src="assets/tree.png" alt="lx -T: a tree with git marks and sizes"></td>
<td width="60%" align="center"><img src="assets/du.png" alt="lx --du: disk usage with bars, largest first"></td>
</tr>
<tr>
<td align="center"><code>lx -T</code></td>
<td align="center"><code>lx --du</code></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/stats.png" alt="lx --stats: lines of code per language" width="760"><br><code>lx --stats</code></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/hex.png" alt="lx --hex: a coloured hex dump" width="720"><br><code>lx --hex</code></td>
</tr>
</table>

- **`-T`** marks git changes (`M` modified, `?` new, `•` a folder with changes inside), and every name is a clickable
  link.
- **`--du`** counts real disk usage like `du`, without following symlinks, sizing subfolders in parallel.
- **`--stats`** recognises languages with the same grammars as the viewer and skips binary files.
- **`--hex`** colours bytes by kind (null, printable, whitespace, control, high), like hexyl.
- All four respect `.gitignore` where it makes sense, and print plain text in a pipe.

## 🌱 direnv and nix-direnv, built in

```sh
eval "$(lx --hook zsh)"     # bash: same with bash · fish: lx --hook fish | source
```

Your `.envrc` files keep working, and **folders you already allowed in direnv stay allowed**: lx records approvals the
same way direnv does and reads direnv's list too.

| Command       | What it does                                                                |
| :------------ | :-------------------------------------------------------------------------- |
| `lx --allow`  | approve the `.envrc` here; with only a `flake.nix`, write `use flake` first |
| `lx --deny`   | block it again (editing an `.envrc` also blocks it until re-approved)       |
| `lx --reload` | rebuild cached Nix shells and reload                                        |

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
lx --json src | jq -r 'select(.git == "modified") | .path'       # changed files
lx --json -a . | jq -r 'select(.kind == "image") | "\(.name) \(.width)x\(.height)"'
```

- **`--json`** prints one object per file: path, kind, description, size, item count, modified time, line count,
  image size, git state and tags.
- **Clean pipes.** Piped output never contains escape sequences: `lx -l | cat` stays aligned.
- **Helpful errors.** `lx: srx: no such file or directory (did you mean src?)`. Exit codes are 0 for success, 1 for
  unreadable paths, 2 for usage errors.
- **Self-describing.** `lx --help-json` lists every flag, exit code, JSON field and environment variable.
- **Never hangs.** `TERM=dumb`, `CI` or `LX_GRAPHICS=never` skip the terminal check entirely.
- **A ready-made skill.** [`skills/lx/SKILL.md`](skills/lx/SKILL.md) teaches Claude Code to use lx, and
  [`AGENTS.md`](AGENTS.md) is for agents working on this repo.

## ⚡ Fast

Measured on a folder with 3,200 entries, release build:

| Command                          |   Time |
| :------------------------------- | -----: |
| `lx` (names, piped)              |  44 ms |
| `lx -l`                          |  96 ms |
| `lx --json`                      | 124 ms |
| `lx` grid, thumbnails cached     | 141 ms |
| `lx` grid in this repo           |   9 ms |
| shell hook, nothing changed      |  ~3 ms |

- **One terminal round trip** detects graphics support, file transfer and the background colour.
- **Every core** renders thumbnails in parallel, and they're cached on disk. Your terminal reads the cached PNGs **by
  path**, so the image data never travels through the terminal connection.
- **Only what changed is redrawn** in `lx -i`: moving the cursor re-sends just the preview.

## ❄️ Nix

```sh
nix run github:pwnwriter/lsx -- -i    # try it
nix profile install github:pwnwriter/lsx
nix develop                          # Rust ≥ 1.100, rust-analyzer, clippy, nextest
```

| Package   | Includes                                                                 |    Closure |
| :-------- | :----------------------------------------------------------------------- | ---------: |
| `default` | lx, completions, agent skill, PDF and video previewers (poppler, ffmpeg) |     367 MB |
| `minimal` | lx, completions, agent skill; PDFs and videos get icons, not thumbnails  |      59 MB |

### Home Manager

```nix
{
  inputs.lx.url = "github:pwnwriter/lsx";

  # in your Home Manager config
  imports = [ inputs.lx.homeModules.default ];

  programs.lx = {
    enable = true;
    envHook = true;      # replaces direnv + nix-direnv (default)
    cdFunction = "l";    # lx -i that cds on quit (default; null to skip)
    lsAliases = false;   # ls -> lx, ll -> lx -l
    agentSkill = false;  # ~/.claude/skills/lx for Claude Code
  };

  programs.direnv.enable = false;  # lx takes over; you get a warning if both are on
}
```

Shell integration follows Home Manager's usual `enableBashIntegration`, `enableZshIntegration` and
`enableFishIntegration` switches.

### NixOS

```nix
imports = [ inputs.lx.nixosModules.default ];
programs.lx.enable = true;   # same options as above, except agentSkill
```

### Overlay

```nix
nixpkgs.overlays = [ inputs.lx.overlays.default ];   # gives you pkgs.lx
```

<details>
<summary><b>Without Nix</b></summary>

```sh
cargo install --git https://github.com/pwnwriter/lsx    # needs Rust ≥ 1.100
lx --completions zsh > ~/.zfunc/_lx                     # or bash, fish
```

For PDF and video thumbnails, install `poppler-utils` (`pdftoppm`) and `ffmpegthumbnailer`.

</details>

## License

[MIT](LICENSE)
