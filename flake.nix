{
  description = "Negative Vibes: scan photo negatives and slides with SANE";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      forAllSystems = f: lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # nix run, nix build, nix profile install
      packages = forAllSystems (pkgs: rec {
        negative-vibes = pkgs.callPackage ./build-aux/nix/package.nix { };
        default = negative-vibes;
      });

      # nix develop
      devShells = forAllSystems (pkgs: {
        default = pkgs.callPackage ./build-aux/nix/shell.nix {
          inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) negative-vibes;
        };
      });

      # pkgs.negative-vibes, built with the importing configuration's nixpkgs
      overlays.default = final: _prev: {
        negative-vibes = final.callPackage ./build-aux/nix/package.nix { };
      };

      # programs.negative-vibes.enable = true;
      homeModules.default = ./build-aux/nix/home-module.nix;

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
