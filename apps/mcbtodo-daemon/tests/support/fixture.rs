//! Standalone helper processes for daemon tests. Keep one in-memory image
//! per source and install private executables only inside each test's home.
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    sync::OnceLock,
};

fn compile(source: &str) -> io::Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("fixture.rs");
    let output = dir.path().join("fixture");
    fs::write(&input, source)?;
    let result = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition=2024", "-Dwarnings", "-Cstrip=debuginfo"])
        .arg(input)
        .arg("-o")
        .arg(&output)
        .output()?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "test fixture compilation failed ({}): {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        )));
    }
    fs::read(output)
}

pub fn install(path: &Path, source: &str, cache: &'static OnceLock<Vec<u8>>) -> io::Result<()> {
    let image = cache.get_or_init(|| compile(source).expect("compiling Rust test fixture"));
    let mut writer = fs::File::create_new(path)?;
    // A parallel fork can inherit this writable descriptor until exec,
    // briefly making our own exec fail with ETXTBSY. The lock lives until
    // the last such descriptor closes. Wait for it on a read-only handle.
    writer.lock()?;
    writer.write_all(image)?;
    writer.set_permissions(fs::Permissions::from_mode(0o700))?;
    drop(writer);
    fs::File::open(path)?.lock_shared()
}
