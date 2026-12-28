# The release derivation contains only mcbtodo. Validate before fetching the
# toolchain. Cargo --locked still resolves and verifies the actual packages.
src:
let
  read = file: builtins.fromTOML (builtins.readFile (src + "/${file}"));
  manifest = read "Cargo.toml";
  deps = manifest.workspace.dependencies or { };
  patches = manifest.patch.crates-io or { };
  packages = (read "Cargo.lock").package or [ ];
  validate =
    name:
    let
      candidates = builtins.filter (p: p.name == name) packages;
      locked = builtins.head candidates;
      declaration = deps.${name} or { };
      dep = if builtins.isString declaration then { version = declaration; } else declaration;
      # libmeros is transitive. Its version is resolved by the published Meros.
      declared =
        if name == "libmeros" && !(deps ? libmeros) then
          true
        else
          builtins.isAttrs dep
          && !(dep ? path || dep ? git || dep ? registry)
          && builtins.elem (dep.version or "") [ locked.version "=${locked.version}" ];
    in
    if
      builtins.length candidates == 1
      && !(builtins.hasAttr name patches)
      && builtins.isString (locked.version or null)
      && locked.version != ""
      && (locked.source or "") == "registry+https://github.com/rust-lang/crates.io-index"
      && builtins.isString (locked.checksum or null)
      && builtins.match "[0-9a-f]{64}" locked.checksum != null
      && declared
    then
      true
    else
      throw ''
        mcbtodo Nix release requires one matching crates.io source and checksum for ${name}.
        Verify the package versions against the published upstream releases.
        For a release publish the matching upstreams, switch Cargo.toml to registry
        dependencies and regenerate Cargo.lock before building this package.
      '';
in
builtins.all validate [ "meros" "meros-dag" "libmeros" ]
