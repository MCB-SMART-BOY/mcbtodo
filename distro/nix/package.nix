{
  lib,
  bashNonInteractive,
  bubblewrap,
  nushell,
  patchelf,
  pkgs,
  pkg-config,
  sqlite,
  stdenv,
  src,
  version ? (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).workspace.package.version,
}:
let
  required = (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).workspace.package.rust-version;
  # Pin the manifest snapshot, not a host compiler. Both Linux architectures
  # get rustc, Cargo and rust-std from the same upstream stable release.
  rustOverlay = import (builtins.fetchTarball {
    url = "https://github.com/oxalica/rust-overlay/archive/88bc42d9c5909c2ef279c8231f6f128805dae3a8.tar.gz";
    sha256 = "sha256-oU9IMC79Amgv5Jl6PtP6srMdS56c/ApC9rKzVBIEIxg=";
  });
  toolchain = (pkgs.extend rustOverlay).rust-bin.stable.latest.minimal;
  platform =
    if lib.versionAtLeast toolchain.version required then
      pkgs.makeRustPlatform {
        rustc = toolchain;
        cargo = toolchain;
      }
    else
      throw "Refresh rust-overlay for stable Rust ${required} or newer";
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
        "rust-toolchain.toml"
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
  nativeBuildInputs = [ pkg-config patchelf ];
  buildInputs = [ sqlite ];
  # cargoSetupHook requests a system AWS-LC during preConfigure. Build the
  # locked aws-lc-sys sources here, keeping system SQLite and other hooks.
  preBuild = ''
    rustc --version
    cargo --version
    test "$(rustc --version | cut -d ' ' -f 2)" = "${toolchain.version}"
    test "$(cargo --version | cut -d ' ' -f 2)" = "${toolchain.version}"
    export AWS_LC_SYS_USE_SYSTEM=0
  '';
  cargoBuildFlags = [
    "--locked"
    "--package=mcbtodo"
    "--bin=mcbtodo"
  ];

  # The Worker starts with a clean environment. Pin these at compile time.
  env = {
    MCBTODO_NIX_BASH = "${bashNonInteractive}/bin/bash";
    MCBTODO_NIX_NU = "${nushell}/bin/nu";
    MCBTODO_NIX_BWRAP = "${bubblewrap}/bin/bwrap";
    MCBTODO_NIX_LOADER = stdenv.cc.bintools.dynamicLinker;
    MCBTODO_NIX_OUTPUT = placeholder "out";
  };

  # The full acceptance suite is run by cargo xtask ci. Several tests
  # exercise host-installed Linux sandbox and script-runner tools.
  doCheck = false;

  postInstall = ''
    test -x "$out/bin/mcbtodo"
    test ! -e "$out/bin/mcb"
    test ! -L "$out/bin/mcb"
    test ! -e "$out/bin/mcbtodo-daemon"
    test ! -e "$out/bin/mcbtodo-worker"
    install -Dm644 "${source}/LICENSE" \
      "$out/share/licenses/mcbtodo/LICENSE"
    install -Dm644 "${source}/docs/third-party-notices.md" \
      "$out/share/licenses/mcbtodo/third-party-notices.md"
    install -Dm644 \
      "${source}/crates/platform/assets/mcbtodo-daemon.service" \
      "$out/lib/systemd/user/mcbtodo-daemon.service"
    substituteInPlace "$out/lib/systemd/user/mcbtodo-daemon.service" \
      --replace-fail '/usr/bin/mcbtodo serve' "\"$out/bin/mcbtodo\" serve"
  '';

  # Use the installed images after RPATH fixups. Record canonical files,
  # not whole outputs or the ambient store. No loader addresses in the result.
  postFixup = ''
    mkdir -p "$out/share/mcbtodo"
    list="$out/share/mcbtodo/sandbox-libraries"
    for image in "$MCBTODO_NIX_BASH" "$MCBTODO_NIX_NU" "$out/bin/mcbtodo"; do
      test "$(patchelf --print-interpreter "$image")" = "$MCBTODO_NIX_LOADER"
      env -i LC_ALL=C "$MCBTODO_NIX_LOADER" --list "$image" > loader-list
      awk '$2 == "=>" {print $1, $3}' loader-list | while read -r name path; do
        real=$(realpath -e "$path")
        [[ "$real" == /nix/store/* ]] || exit 1
        printf '%s %s\n' "$name" "$real"
      done >> "$list"
    done
    test -s "$list"
    LC_ALL=C sort -u -o "$list" "$list"
  '';

  # Exercise the installed entry points, including the one referenced by
  # the user service. No session bus, writable vault or running daemon needed.
  doInstallCheck = stdenv.buildPlatform.canExecute stdenv.hostPlatform;
  nativeInstallCheckInputs = [ pkgs.jq ];
  installCheckPhase = ''
    runHook preInstallCheck
    test "$("$out/bin/mcbtodo" --version)" = "mcbtodo $version"
    "$out/bin/mcbtodo" --build-info | jq -e --arg version "$version" \
      '.program == "mcbtodo" and .version == $version and (.workspace_ipc | type == "number" and . > 0) and (.workspace_contract | type == "string" and length > 0)'
    grep -Fx "ExecStart=\"$out/bin/mcbtodo\" serve" "$out/lib/systemd/user/mcbtodo-daemon.service"
    "$out/bin/mcbtodo" serve --help >/dev/null
    # Compare the final package file against the actual installer template.
    home=$(mktemp -d)
    env -i HOME="$home" "$out/bin/mcbtodo" service install
    cmp "$home/.config/systemd/user/mcbtodo-daemon.service" \
      "$out/lib/systemd/user/mcbtodo-daemon.service"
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
