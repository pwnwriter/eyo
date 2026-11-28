# programs.eyo for Home Manager.
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.eyo;
  shared = import ./options.nix {
    inherit lib pkgs;
    package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
  };
in
{
  options.programs.eyo = shared.options // {
    enableBashIntegration = lib.hm.shell.mkBashIntegrationOption { inherit config; };
    enableZshIntegration = lib.hm.shell.mkZshIntegrationOption { inherit config; };
    enableFishIntegration = lib.hm.shell.mkFishIntegrationOption { inherit config; };

    historyFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default =
        if config.programs.zsh.enable then
          config.programs.zsh.history.path
        else if config.programs.bash.enable then
          config.programs.bash.historyFile
        else
          null;
      defaultText = lib.literalExpression "config.programs.zsh.history.path (or programs.bash.historyFile)";
      example = "$HOME/.local/share/zsh/history";
      description = ''
        The shell's own history file. The Ctrl+R picker takes in what it
        gained each time it opens, so commands typed before setup (or in a
        shell without the hook) are there too. `null` lets eyo look for it.
      '';
    };

    agentSkill = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Install the eyo skill for Claude Code in `~/.claude/skills/eyo`.";
    };
  };

  config = lib.mkIf cfg.enable {
    warnings =
      lib.optional (cfg.envHook && config.programs.direnv.enable) ''
        programs.eyo.envHook and programs.direnv are both enabled; .envrc files would load twice.
        Disable programs.direnv (eyo replaces direnv and nix-direnv) or set programs.eyo.envHook = false.
      ''
      ++ lib.optional (cfg.jumpCommand != null && config.programs.zoxide.enable) ''
        programs.eyo.jumpCommand and programs.zoxide are both enabled; both define `z`.
        Disable programs.zoxide (eyo imports its history on first use) or set programs.eyo.jumpCommand = null.
      ''
      ++ lib.optional (cfg.history && config.programs.atuin.enable) ''
        programs.eyo.history and programs.atuin are both enabled; both record commands and want Ctrl+R.
        Disable programs.atuin or set programs.eyo.history = false.
      '';

    home.packages = [ cfg.package ];
    home.shellAliases = shared.aliases cfg;
    home.sessionVariables = lib.mkIf (cfg.history && cfg.historyFile != null) {
      EYO_HISTFILE = cfg.historyFile;
    };

    # After the rest of the shell setup, so Ctrl+R is eyo's even with fzf's
    # shell integration on (it binds the key too).
    programs.bash.initExtra = lib.mkIf cfg.enableBashIntegration (lib.mkAfter (shared.init cfg "bash"));
    programs.zsh.initContent = lib.mkIf cfg.enableZshIntegration (
      lib.mkOrder 1500 (shared.init cfg "zsh")
    );
    programs.fish.interactiveShellInit = lib.mkIf cfg.enableFishIntegration (
      lib.mkAfter (shared.init cfg "fish")
    );

    home.file.".claude/skills/eyo/SKILL.md" = lib.mkIf cfg.agentSkill {
      source = "${cfg.package}/share/eyo/skills/eyo/SKILL.md";
    };
  };
}
