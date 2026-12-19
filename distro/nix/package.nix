{
  lib,
  pkgs,
  pkg-config,
  rustPlatform,
  sqlite,
  src,
  version ? (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).workspace.package.version,
}:
let
  required = (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).workspace.package.rust-version;
  toolchain = "rustPackages_" + builtins.replaceStrings [ "." ] [ "_" ] required;
  platform =
    if lib.versionAtLeast rustPlatform.rust.rustc.version required then
      rustPlatform
    else
      pkgs.${toolchain}.rustPlatform or (throw "Update nixpkgs to provide Rust ${required} or newer");
  source = lib.cleanSourceWith {
    inherit src;
    filter =
      path: type:
      let
        relativePath = lib.removePrefix "${toString src}/" (toString path);
        sourceDirectories = [
          ".cargo"
          "apps"
          "crates"
          "xtask"
        ];
      in
      relativePath == toString src
      || builtins.elem relativePath [
        "Cargo.toml"
        "Cargo.lock"
        "LICENSE"
        "README.md"
        "docs"
        "docs/third-party-notices.md"
      ]
      || builtins.any (
        directory:
        relativePath == directory || lib.hasPrefix "${directory}/" relativePath
      ) sourceDirectories;
  };
in
platform.buildRustPackage {
  pname = "mcbtodo";
  inherit version;
  src = source;

  cargoLock.lockFile = "${source}/Cargo.lock";
  # The nixpkgs Cargo hook selects system SQLite even with rusqlite's bundled feature.
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ sqlite ];
  cargoBuildFlags = [
    "--locked"
    "--workspace"
    "--bin=mcb"
    "--bin=mcbtodo"
    "--bin=mcbtodo-daemon"
    "--bin=mcbtodo-worker"
  ];

  # The full acceptance suite is run by cargo xtask ci. Several tests
  # exercise host-installed Linux sandbox and script-runner tools.
  doCheck = false;

  postInstall = ''
    test -x "$out/bin/mcb"
    install -Dm644 "${source}/LICENSE" \
      "$out/share/licenses/mcbtodo/LICENSE"
    install -Dm644 "${source}/docs/third-party-notices.md" \
      "$out/share/licenses/mcbtodo/third-party-notices.md"
    install -Dm644 \
      "${source}/apps/mcbtodo-daemon/assets/mcbtodo-daemon.service" \
      "$out/lib/systemd/user/mcbtodo-daemon.service"
    substituteInPlace "$out/lib/systemd/user/mcbtodo-daemon.service" \
      --replace-fail '/usr/bin/mcbtodo-daemon' "$out/bin/mcbtodo-daemon"
  '';

  meta = {
    description = "A local-first task manager with a calendar TUI and workflow automation";
    homepage = "https://github.com/MCB-SMART-BOY/mcbtodo";
    license = lib.licenses.asl20;
    mainProgram = "mcbtodo";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
}
