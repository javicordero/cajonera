self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.cajonera;
in
{
  options.programs.cajonera = {
    enable = lib.mkEnableOption "the Cajonera file manager";
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "cajonera.packages.\${system}.default";
      description = "Cajonera package to install.";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
  };
}
