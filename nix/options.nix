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
    enable = mkEnableOption "eyo, ls with previews, a file manager, jumping and .envrc loading";

    package = mkOption {
      type = types.package;
      default = package;
      defaultText = lib.literalExpression "eyo.packages.\${system}.bin";
      description = "The eyo package: the prebuilt release binary by default; `eyo.packages.\${system}.default` builds from source.";
    };

    envHook = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Load `.envrc` files on `cd`, replacing direnv and nix-direnv
        (`use flake` and `use nix` are cached and GC-rooted).
      '';
    };

    jumpCommand = mkOption {
      type = types.nullOr types.str;
      default = "z";
      example = "j";
      description = ''
        Name of the zoxide-style jump command; `<name>i` picks interactively.
        Visits are counted either way. `null` to skip the commands.
      '';
    };

    history = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Record each command with where it ran, whether it worked and how long
        it took, and put eyo's history picker on Ctrl+R, in place of fzf's
        (the Home Manager module loads after fzf, so the key is eyo's).
      '';
    };

    cdFunction = mkOption {
      type = types.nullOr types.str;
      default = "l";
      example = "y";
      description = "Name of a shell function that runs `eyo open` and changes to its last folder on quit. `null` to skip.";
    };

    lsAliases = mkOption {
      type = types.bool;
      default = false;
      description = "Alias `ls` to `eyo` and `ll` to `eyo -l`.";
    };
  };

  # The interactive shell init for one shell: `eyo init` with the options.
  init =
    cfg: shell:
    let
      flags = lib.escapeShellArgs (
        [
          "--cmd"
          (if cfg.jumpCommand == null then "none" else cfg.jumpCommand)
          "--open"
          (if cfg.cdFunction == null then "none" else cfg.cdFunction)
        ]
        ++ lib.optional (!cfg.envHook) "--no-env"
        ++ lib.optional (!cfg.history) "--no-history"
      );
      eyo = lib.getExe cfg.package;
    in
    if shell == "fish" then
      "${eyo} init fish ${flags} | source"
    else
      ''eval "$(${eyo} init ${shell} ${flags})"'';

  aliases =
    cfg:
    lib.optionalAttrs cfg.lsAliases {
      ls = "eyo";
      ll = "eyo -l";
    };
}
