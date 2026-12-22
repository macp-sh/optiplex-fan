{ lib, rustPlatform }:
rustPlatform.buildRustPackage {
  pname = "optiplex-fan";
  version = (lib.importTOML ../Cargo.toml).package.version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ../Cargo.toml ../Cargo.lock ../src ../tests ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  meta = {
    description = "Quiet, smooth fan control for the Dell OptiPlex 7000 Micro";
    homepage = "https://github.com/macp-sh/optiplex-fan";
    license = lib.licenses.mit;
    mainProgram = "optiplex-fan";
    platforms = [ "x86_64-linux" ];
  };
}
