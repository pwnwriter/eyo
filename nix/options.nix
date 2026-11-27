# Options and shell setup shared by the Home Manager and NixOS modules.
{
  lib,
  pkgs,
  package,
}:

let
  inherit (lib) mkEnableOption mkOption types;
in
{
  options = {
    enable = mkEnableOption "lx, ls with previews, a file viewer and a file manager";

    package = mkOption {
      type = types.package;
      default = package;
      defaultText = lib.literalExpression "lx.packages.\${system}.default";
      description = "The lx package.";
    };

    envHook = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Load `.envrc` files on `cd`, replacing direnv and nix-direnv
        (`use flake` and `use nix` are cached and GC-rooted).
      '';
    };

    cdFunction = mkOption {
      type = types.nullOr types.str;
      default = "l";
      example = "y";
      description = "Name of a shell function that runs `lx -i` and changes to its last folder on quit. `null` to skip.";
    };

    lsAliases = mkOption {
      type = types.bool;
      default = false;
      description = "Alias `ls` to `lx` and `ll` to `lx -l`.";
    };
  };

  # The interactive shell init for one shell.
  init =
    cfg: shell:
    let
      fish = shell == "fish";
      hook = if fish then "lx --hook fish | source" else ''eval "$(lx --hook ${shell})"'';
      cd =
        if fish then
          ''
            function ${cfg.cdFunction}
                set -l f (mktemp)
                command lx -i --cwd-file=$f $argv
                test -s $f; and cd (cat $f)
                rm -f $f
            end''
        else
          ''
            ${cfg.cdFunction}() {
              local f; f="$(mktemp)"
              command lx -i --cwd-file="$f" "$@"
              [ -s "$f" ] && cd -- "$(cat "$f")"
              rm -f "$f"
            }'';
    in
    lib.concatStringsSep "\n" (
      lib.optional cfg.envHook hook ++ lib.optional (cfg.cdFunction != null) cd
    );

  aliases =
    cfg:
    lib.optionalAttrs cfg.lsAliases {
      ls = "lx";
      ll = "lx -l";
    };
}
