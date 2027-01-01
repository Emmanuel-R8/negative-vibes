# Home Manager: programs.negative-vibes.enable = true;
# The scanner driver belongs to the system (`hardware.sane` on NixOS).
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.negative-vibes;
in
{
  options.programs.negative-vibes = {
    enable = lib.mkEnableOption "Negative Vibes, for scanning photo negatives and slides";
    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.callPackage ./package.nix { };
      defaultText = lib.literalExpression "pkgs.callPackage ./package.nix { }";
      description = "The Negative Vibes package to install.";
    };
    help = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Whether to install Yelp, which shows the help (F1).";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ] ++ lib.optional cfg.help pkgs.yelp;
  };
}
