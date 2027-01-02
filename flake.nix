{
  description = "Cajonera, a native file manager";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          cajonera = pkgs.callPackage ./nix/package.nix { src = self; };
          default = self.packages.${system}.cajonera;
        }
      );

      apps = forAllSystems (system: {
        cajonera = {
          type = "app";
          program = "${self.packages.${system}.cajonera}/bin/cajonera";
          meta.description = "Native file manager";
        };
        default = self.apps.${system}.cajonera;
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.callPackage ./nix/devshell.nix {
            cajonera = self.packages.${system}.cajonera;
          };
        }
      );

      nixosModules.default = import ./nix/module.nix self;
    };
}
