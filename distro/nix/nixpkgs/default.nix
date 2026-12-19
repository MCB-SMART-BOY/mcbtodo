{
  pkgs ? import <nixpkgs> { },
  src ? ../../..,
  version ? (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).workspace.package.version,
}:
pkgs.callPackage ../package.nix { inherit src version; }
