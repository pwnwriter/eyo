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
      '';

    home.packages = [ cfg.package ];
    home.shellAliases = shared.aliases cfg;

    programs.bash.initExtra = lib.mkIf cfg.enableBashIntegration (shared.init cfg "bash");
    programs.zsh.initContent = lib.mkIf cfg.enableZshIntegration (shared.init cfg "zsh");
    programs.fish.interactiveShellInit = lib.mkIf cfg.enableFishIntegration (shared.init cfg "fish");

    home.file.".claude/skills/eyo/SKILL.md" = lib.mkIf cfg.agentSkill {
      source = "${cfg.package}/share/eyo/skills/eyo/SKILL.md";
    };
  };
}
