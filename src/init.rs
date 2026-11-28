//! `eyo init <shell>`: one line in the rc file sets up everything. A single
//! hook runs on every prompt and cd: it loads `.envrc` and counts the visit in
//! the same process, so jumping costs no extra fork.

use std::io::{self, Write};

use crate::cli::Init;
use crate::env::Shell;

pub fn print(init: &Init) -> io::Result<()> {
    let name = |n: &str| (!n.is_empty() && n != "none").then(|| n.to_owned());
    let (cmd, open) = (name(&init.cmd), name(&init.open));
    for n in cmd.iter().chain(&open) {
        if !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(io::Error::other(format!("{n:?} is not a valid command name")));
        }
    }
    let mut out = hook(init.shell, !init.no_env).to_owned();
    if !init.no_history {
        out += history(init.shell);
    }
    if let Some(cmd) = &cmd {
        out += &jump(init.shell).replace("{cmd}", cmd);
    }
    if let Some(open) = &open {
        out += &cd_on_exit(init.shell).replace("{open}", open);
    }
    io::stdout().lock().write_all(out.as_bytes())
}

/// Runs before each prompt; `--visit` only when the folder changed. zsh's
/// chpwd runs it at once (so `cd dir && make` sees the env) and the prompt
/// right after skips it.
fn hook(shell: Shell, env: bool) -> &'static str {
    match (shell, env) {
        (Shell::Zsh, true) => {
            r#"_eyo_pwd=$PWD
_eyo_hook() {
  trap -- '' SIGINT
  local visit=
  [[ $PWD == "$_eyo_pwd" ]] || { _eyo_pwd=$PWD; visit=--visit; }
  eval "$(command eyo env diff zsh $visit)"
  trap - SIGINT
}
_eyo_chpwd() { _eyo_hook; _eyo_fresh=1; }
_eyo_precmd() { if (( ${_eyo_fresh:-0} )); then _eyo_fresh=0; else _eyo_hook; fi; }
typeset -ag precmd_functions chpwd_functions
(( ${precmd_functions[(I)_eyo_precmd]} )) || precmd_functions=(_eyo_precmd $precmd_functions)
(( ${chpwd_functions[(I)_eyo_chpwd]} )) || chpwd_functions=(_eyo_chpwd $chpwd_functions)
"#
        }
        (Shell::Zsh, false) => {
            r#"_eyo_chpwd() { command eyo jump add -- "$PWD"; }
typeset -ag chpwd_functions
(( ${chpwd_functions[(I)_eyo_chpwd]} )) || chpwd_functions+=(_eyo_chpwd)
"#
        }
        (Shell::Bash, true) => {
            r#"_eyo_pwd=$PWD
_eyo_hook() {
  local status=$? visit=
  trap -- '' SIGINT
  [[ $PWD == "$_eyo_pwd" ]] || { _eyo_pwd=$PWD; visit=--visit; }
  eval "$(command eyo env diff bash $visit)"
  trap - SIGINT
  return $status
}
[[ ";${PROMPT_COMMAND[*]:-};" == *";_eyo_hook;"* ]] || PROMPT_COMMAND="_eyo_hook${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"#
        }
        (Shell::Bash, false) => {
            r#"_eyo_pwd=$PWD
_eyo_hook() {
  local status=$?
  [[ $PWD == "$_eyo_pwd" ]] || { _eyo_pwd=$PWD; command eyo jump add -- "$PWD"; }
  return $status
}
[[ ";${PROMPT_COMMAND[*]:-};" == *";_eyo_hook;"* ]] || PROMPT_COMMAND="_eyo_hook${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"#
        }
        (Shell::Fish, true) => {
            r#"set -g _eyo_pwd $PWD
function __eyo_hook --on-event fish_prompt --on-variable PWD
    if test "$PWD" != "$_eyo_pwd"
        set -g _eyo_pwd $PWD
        command eyo env diff fish --visit | source
    else
        command eyo env diff fish | source
    end
end
"#
        }
        (Shell::Fish, false) => {
            r#"function __eyo_hook --on-variable PWD
    command eyo jump add -- $PWD
end
"#
        }
    }
}

/// Record each command with where it ran, its status and how long it took,
/// and put the picker on Ctrl+R. Printed after the hook, so it runs first on
/// each prompt and sees the command's own exit status.
fn history(shell: Shell) -> &'static str {
    match shell {
        Shell::Zsh => {
            r#"zmodload zsh/datetime 2>/dev/null
_eyo_session=$$$RANDOM
_eyo_preexec() { _eyo_cmd=$1; _eyo_dir=$PWD; _eyo_start=$EPOCHREALTIME; }
_eyo_history() {
  local s=$?
  if [[ -n ${_eyo_cmd-} ]]; then
    local took=$(( (EPOCHREALTIME - _eyo_start) * 1000 ))
    command eyo history add --exit $s --took ${took%.*} --session $_eyo_session --dir "$_eyo_dir" -- "$_eyo_cmd"
    _eyo_cmd=
  fi
  return $s
}
_eyo_history_widget() {
  local pick
  pick="$(HISTFILE=$HISTFILE command eyo history --widget --session $_eyo_session --query "$BUFFER" </dev/tty)"
  if [[ -n $pick ]]; then
    BUFFER=${pick#*$'\n'}; CURSOR=$#BUFFER
    [[ ${pick%%$'\n'*} == run ]] && { zle reset-prompt; zle accept-line; return; }
  fi
  zle reset-prompt
}
typeset -ag preexec_functions precmd_functions
(( ${preexec_functions[(I)_eyo_preexec]} )) || preexec_functions+=(_eyo_preexec)
(( ${precmd_functions[(I)_eyo_history]} )) || precmd_functions=(_eyo_history $precmd_functions)
zle -N _eyo_history_widget
bindkey -M emacs '^R' _eyo_history_widget
bindkey -M viins '^R' _eyo_history_widget
bindkey -M vicmd '^R' _eyo_history_widget
"#
        }
        Shell::Bash => {
            r#"_eyo_session=$$$RANDOM
_eyo_seen=
_eyo_history() {
  local s=$? line
  line=$(HISTTIMEFORMAT= builtin history 1)
  if [[ $line =~ ^[[:space:]]*([0-9]+)[*[:space:]]+(.*)$ ]]; then
    if [[ -n $_eyo_seen && ${BASH_REMATCH[1]} != "$_eyo_seen" ]]; then
      command eyo history add --exit $s --session $_eyo_session --dir "$PWD" -- "${BASH_REMATCH[2]}"
    fi
    _eyo_seen=${BASH_REMATCH[1]}
  fi
  return $s
}
_eyo_history_widget() {
  local pick
  pick="$(HISTFILE=$HISTFILE command eyo history --widget --session $_eyo_session --query "$READLINE_LINE" </dev/tty)"
  # bash can't press Enter from a widget, so both put it on the line.
  if [[ -n $pick ]]; then READLINE_LINE=${pick#*$'\n'}; READLINE_POINT=${#READLINE_LINE}; fi
}
[[ ";${PROMPT_COMMAND[*]:-};" == *";_eyo_history;"* ]] || PROMPT_COMMAND="_eyo_history${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
bind -x '"\C-r": _eyo_history_widget' 2>/dev/null
"#
        }
        Shell::Fish => {
            r#"set -g _eyo_session $fish_pid(random)
function __eyo_history --on-event fish_postexec
    set -l s $status
    test -n "$argv[1]"; or return
    command eyo history add --exit $s --took $CMD_DURATION --session $_eyo_session --dir $PWD -- $argv[1]
end
function __eyo_history_widget
    set -l pick (command eyo history --widget --session $_eyo_session --query (commandline) </dev/tty)
    if test (count $pick) -ge 2
        commandline -r -- (string join \n -- $pick[2..])
        commandline -f repaint
        test "$pick[1]" = run; and commandline -f execute
    else
        commandline -f repaint
    end
end
bind \cr __eyo_history_widget
bind -M insert \cr __eyo_history_widget 2>/dev/null
"#
        }
    }
}

/// `z` and `zi`, with zoxide's conventions: no argument goes home, `-` goes
/// back, a real folder is just cd.
fn jump(shell: Shell) -> &'static str {
    match shell {
        Shell::Zsh | Shell::Bash => {
            r#"\unalias {cmd} {cmd}i 2>/dev/null
{cmd}() {
  if [[ $# -eq 0 ]]; then builtin cd ~
  elif [[ $# -eq 1 && $1 == - ]]; then builtin cd -
  elif [[ $# -eq 1 && -d $1 ]]; then builtin cd -- "$1"
  else local d; d="$(command eyo jump -- "$@")" && builtin cd -- "$d"
  fi
}
{cmd}i() { local d; d="$(command eyo jump -i -- "$@")" && builtin cd -- "$d"; }
"#
        }
        Shell::Fish => {
            r#"function {cmd}
    if test (count $argv) -eq 0
        builtin cd ~
    else if test (count $argv) -eq 1; and test "$argv[1]" = -
        builtin cd -
    else if test (count $argv) -eq 1; and test -d "$argv[1]"
        builtin cd -- $argv[1]
    else
        set -l d (command eyo jump -- $argv); and builtin cd -- $d
    end
end
function {cmd}i
    set -l d (command eyo jump -i -- $argv); and builtin cd -- $d
end
"#
        }
    }
}

fn cd_on_exit(shell: Shell) -> &'static str {
    match shell {
        Shell::Zsh | Shell::Bash => {
            r#"\unalias {open} 2>/dev/null
{open}() {
  local f; f="$(mktemp)" || return
  command eyo open --cwd-file="$f" "$@"
  [ -s "$f" ] && builtin cd -- "$(cat -- "$f")"
  rm -f -- "$f"
}
"#
        }
        Shell::Fish => {
            r#"function {open}
    set -l f (mktemp); or return
    command eyo open --cwd-file=$f $argv
    test -s $f; and builtin cd -- (cat -- $f)
    rm -f -- $f
end
"#
        }
    }
}
