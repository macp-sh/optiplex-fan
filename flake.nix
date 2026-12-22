{
  description = "Quiet, smooth fan control for the Dell OptiPlex 7000 Micro";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { self, nixpkgs }:
    let pkgs = nixpkgs.legacyPackages.x86_64-linux;
    in {
      packages.x86_64-linux.default = pkgs.callPackage ./nix/package.nix { };
      nixosModules.default = ./nix/module.nix;
      checks.x86_64-linux = {
        package = self.packages.x86_64-linux.default;
        failsafes = pkgs.testers.runNixOSTest (import ./nix/test.nix { module = self.nixosModules.default; });
      };
    };
}
