---
name: lx
description: List, inspect and read files with lx. Use for directory listings that need file kinds, sizes, line counts, image dimensions or git state as JSON, for reading highlighted source files, or for finding a mistyped path.
---

# lx

`lx` is `ls`, `bat` and a file manager in one. For an agent, the useful parts are its JSON output and its plain-text output when piped.

## List a folder as data

```sh
lx --json src            # one JSON object per entry (NDJSON)
lx --json -a .           # include dotfiles
lx --json -t src | head  # newest first; -S largest first, -r reverses
lx --json a.rs b.png     # specific files
```

Each line holds `path`, `name`, `kind`, `type`, `size` (files), `items` (folders), `modified` (RFC 3339 UTC), `hidden`, and when they apply: `symlink`, `executable`, `lines` (text up to 8 MiB), `width`/`height` (raster images), `git` (inside a repository) and `tags`.

`kind` is one of `folder image vector code text pdf video audio archive executable binary empty broken-link`.
`git` is one of `clean modified added deleted renamed untracked ignored conflicted`; a folder is `modified` when anything inside changed.

```sh
lx --json src | jq -r 'select(.git == "modified") | .path'      # changed files
lx --json -a . | jq -r 'select(.kind == "image") | "\(.name) \(.width)x\(.height)"'
lx --json src | jq -s 'map(.lines // 0) | add'                   # total lines
```

## Small tools

```sh
lx -T -L 2 src   # tree with git marks and sizes, skipping ignored files (-a: everything)
lx --du .        # disk usage per entry, largest first
lx --stats .     # files, lines, blank lines and bytes per language
lx --hex f.bin   # hex dump
```

All print plain text when piped.

## Read files

`lx file.rs` prints the file. In a pipe it prints the raw bytes, exactly like `cat`, so it is safe to use anywhere.

## Errors and exit codes

- 0: success
- 1: some paths could not be read. Each is reported on stderr, often with a fix: `lx: srx: no such file or directory (did you mean src?)`
- 2: usage error

## Discover everything else

`lx --help-json` prints every flag, value, default, exit code and JSON field.

## Things to avoid

- `lx -i` is an interactive file manager. Don't run it from an agent.
- `lx -p` and the thumbnail grid draw images for people in kitty-graphics terminals. They print nothing useful in a pipe.
- lx never waits on the terminal when stdout is a pipe, `TERM=dumb`, `CI` is set or `LX_GRAPHICS=never`.
