# The part of direnv's stdlib that .envrc files actually use.

log_status() { echo "eyo: $*" >&2; }
log_error() { echo "eyo: error: $*" >&2; }
has() { type "$1" &>/dev/null; }
expand_path() { if [[ $1 == /* ]]; then echo "$1"; else echo "$PWD/${1#./}"; fi; }
strict_env() { set -euo pipefail; }
unstrict_env() { set +euo pipefail; }

watch_file() {
  local f
  for f in "$@"; do EYO_WATCH="${EYO_WATCH:+$EYO_WATCH:}$(expand_path "$f")"; done
  export EYO_WATCH
}

path_add() {
  local var=$1 i dir
  shift
  for ((i = $#; i > 0; i--)); do
    dir=$(expand_path "${!i}")
    export "$var=$dir${!var:+:${!var}}"
  done
}
PATH_add() { path_add PATH "$@"; }
MANPATH_add() { path_add MANPATH "$@"; }

dotenv() {
  local f=${1:-.env}
  watch_file "$f"
  [[ -f $f ]] || { log_error "$f not found"; return 1; }
  set -a
  source "$f"
  set +a
}
dotenv_if_exists() {
  watch_file "${1:-.env}"
  [[ -f ${1:-.env} ]] && dotenv "$@"
  return 0
}

source_env() {
  local rc=$1
  [[ -d $rc ]] && rc=$rc/.envrc
  watch_file "$rc"
  pushd "$(dirname "$rc")" >/dev/null || return 1
  source "./$(basename "$rc")"
  popd >/dev/null || return 1
}
source_env_if_exists() {
  watch_file "$1"
  [[ -f $1 ]] && source_env "$1"
  return 0
}
source_up() {
  local name=${1:-.envrc} dir
  dir=$(cd .. && pwd)
  while [[ $dir != / ]]; do
    [[ -f $dir/$name ]] && { source_env "$dir/$name"; return; }
    dir=$(dirname "$dir")
  done
}
source_up_if_exists() { source_up "$@" || true; }

env_vars_required() {
  local v missing=0
  for v; do [[ -n ${!v-} ]] || { log_error "$v is required"; missing=1; }; done
  return $missing
}

use() { local what=$1; shift; "use_$what" "$@"; }

# nix-direnv: cached, GC-rooted dev shells.
use_flake() {
  watch_file flake.nix flake.lock devshell.toml
  local rc
  rc=$("$EYO_BIN" env use-flake "${1:-.}") && _eyo_import "$rc"
}
use_nix() {
  local file=${1:-}
  [[ -z $file ]] && { [[ -f shell.nix ]] && file=shell.nix || file=default.nix; }
  watch_file "$file"
  local rc
  rc=$("$EYO_BIN" env use-nix "$file") && _eyo_import "$rc"
}

# Nix's dev-env script points these at a build sandbox; keep the user's.
_eyo_import() {
  local v saved=()
  for v in TMP TMPDIR TEMP TEMPDIR NIX_BUILD_TOP; do saved+=("$v=${!v-__eyo_unset__}"); done
  source "$1"
  for v in "${saved[@]}"; do
    if [[ ${v#*=} == __eyo_unset__ ]]; then unset "${v%%=*}"; else export "$v"; fi
  done
}
