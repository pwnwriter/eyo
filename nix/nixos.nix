# programs.eyo for NixOS: system-wide, for every interactive shell.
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
  options.programs.eyo = shared.options;

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
    environment.shellAliases = shared.aliases cfg;
    programs.bash.interactiveShellInit = shared.init cfg "bash";
    programs.zsh.interactiveShellInit = shared.init cfg "zsh";
    programs.fish.interactiveShellInit = shared.init cfg "fish";
  };
}
