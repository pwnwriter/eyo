---
name: eyo
description: List, inspect and read files with eyo. Use for directory listings that need file kinds, sizes, line counts, image dimensions or git state as JSON, for reading highlighted source files, or for finding a mistyped path.
---

# eyo

`eyo` is `ls`, `bat`, a file manager and a folder jumper in one. For an agent, the useful parts are its JSON output and its plain-text output when piped.

## List a folder as data

```sh
eyo --json src            # one JSON object per entry (NDJSON)
eyo --json -a .           # include dotfiles
eyo --json -t src | head  # newest first; -S largest first, -r reverses
eyo --json a.rs b.png     # specific files
```

Each line holds `path`, `name`, `kind`, `type`, `size` (files), `items` (folders), `modified` (RFC 3339 UTC), `hidden`, and when they apply: `symlink`, `executable`, `lines` (text up to 8 MiB), `width`/`height` (raster images), `git` (inside a repository) and `tags`.

`kind` is one of `folder image vector code text pdf video audio archive executable binary empty broken-link`.
`git` is one of `clean modified added deleted renamed untracked ignored conflicted`; a folder is `modified` when anything inside changed.

```sh
eyo --json src | jq -r 'select(.git == "modified") | .path'      # changed files
eyo --json -a . | jq -r 'select(.kind == "image") | "\(.name) \(.width)x\(.height)"'
eyo --json src | jq -s 'map(.lines // 0) | add'                   # total lines
```

## Small tools

```sh
eyo tree -L 2 src  # tree with git marks and sizes, skipping ignored files (-a: everything)
eyo du .           # disk usage per entry, largest first
eyo stats .        # files, lines, blank lines and bytes per language
eyo ports --json   # what listens on each port: program, pid, folder, branch, memory, url
eyo ports 3000 --kill  # stop whatever holds :3000 (exit 1 if nothing does)
eyo history --json -n 20 -q cargo  # recent shell commands: command, exit, took_ms, dir, runs, time
eyo hex f.bin      # hex dump
```

All print plain text when piped.

## Find a folder

```sh
eyo jump proj            # the folder the user visits most that matches 'proj' (exit 1 if none)
eyo jump --json proj     # every match: path, score, rank, visited
```

The matches come from the folders the user has `cd`ed into, so this answers "where is the project called X".

## Read files

`eyo file.rs` prints the file. In a pipe it prints the raw bytes, exactly like `cat`, so it is safe to use anywhere.

## Errors and exit codes

- 0: success
- 1: some paths could not be read. Each is reported on stderr, often with a fix: `eyo: srx: no such file or directory (did you mean src?)`
- 2: usage error

## Discover everything else

`eyo schema` prints every command, flag, value, default, exit code and JSON field.

## Things to avoid

- `eyo open` (the file manager), `eyo jump -i` and `eyo history` without `--list`/`--json` are interactive. Don't run them from an agent.
- `eyo look` and the thumbnail grid draw images for people in kitty-graphics terminals. They print nothing useful in a pipe.
- eyo never waits on the terminal when stdout is a pipe, `TERM=dumb`, `CI` is set or `EYO_GRAPHICS=never`.
