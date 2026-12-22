# The NixOS service: systemd/optiplex-fan.service, with only the commands replaced, so there is one copy of the unit.
{ config, lib, pkgs, utils, ... }:
let
  cfg = config.services.optiplex-fan;
  unit = pkgs.runCommand "optiplex-fan-unit" { } ''
    install -Dm644 ${../systemd/optiplex-fan.service} $out/lib/systemd/system/optiplex-fan.service
  '';
  # The leading "" clears the unit's own command, which would otherwise run as well.
  command = args: [ "" (utils.escapeSystemdExecArgs ([ (lib.getExe cfg.package) ] ++ args)) ];
in
{
  options.services.optiplex-fan = {
    enable = lib.mkEnableOption "quiet, smooth fan control for the Dell OptiPlex 7000 Micro";
    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.callPackage ./package.nix { };
      defaultText = lib.literalExpression "pkgs.callPackage ./package.nix { }";
      description = "The optiplex-fan package.";
    };
    extraArgs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "--quiet-rpm" "1800" ];
      description = "Options for `optiplex-fan run`.";
    };
  };

  config = lib.mkIf cfg.enable {
    boot.kernelModules = [ "coretemp" "dell_smm_hwmon" ];
    environment.systemPackages = [ cfg.package ];
    systemd.packages = [ unit ];
    systemd.services.optiplex-fan = {
      # systemd.packages does not act on [Install].
      wantedBy = [ "multi-user.target" ];
      serviceConfig.ExecStart = command ([ "run" ] ++ cfg.extraArgs);
      serviceConfig.ExecStopPost = command [ "release" ];
    };
  };
}
