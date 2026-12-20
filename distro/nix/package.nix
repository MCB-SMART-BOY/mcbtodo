{
  lib,
  pkgs,
  pkg-config,
  rustPlatform,
  sqlite,
  stdenv,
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
    "--package=mcbtodo"
    "--bin=mcbtodo"
  ];

  # The full acceptance suite is run by cargo xtask ci. Several tests
  # exercise host-installed Linux sandbox and script-runner tools.
  doCheck = false;

  postInstall = ''
    test -x "$out/bin/mcbtodo"
    ln -s mcbtodo "$out/bin/mcb"
    test ! -e "$out/bin/mcbtodo-daemon"
    test ! -e "$out/bin/mcbtodo-worker"
    install -Dm644 "${source}/LICENSE" \
      "$out/share/licenses/mcbtodo/LICENSE"
    install -Dm644 "${source}/docs/third-party-notices.md" \
      "$out/share/licenses/mcbtodo/third-party-notices.md"
    install -Dm644 \
      "${source}/apps/mcbtodo-daemon/assets/mcbtodo-daemon.service" \
      "$out/lib/systemd/user/mcbtodo-daemon.service"
    substituteInPlace "$out/lib/systemd/user/mcbtodo-daemon.service" \
      --replace-fail '/usr/bin/mcbtodo serve' "$out/bin/mcbtodo serve"
  '';

  # Exercise the installed entry points, including the one referenced by
  # the user service. No session bus, writable vault or running daemon needed.
  doInstallCheck = stdenv.buildPlatform.canExecute stdenv.hostPlatform;
  installCheckPhase = ''
    runHook preInstallCheck
    test "$("$out/bin/mcbtodo" --version)" = "mcbtodo $version"
    test "$("$out/bin/mcb" --version)" = "mcb $version"
    grep -Fx "ExecStart=$out/bin/mcbtodo serve" "$out/lib/systemd/user/mcbtodo-daemon.service"
    "$out/bin/mcbtodo" serve --help >/dev/null
    "$out/bin/mcbtodo" service install --help >/dev/null
    runHook postInstallCheck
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
