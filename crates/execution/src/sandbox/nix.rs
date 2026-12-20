//! Nix packages pin host tools at build time. Never consult the user's
//! environment, profile, registry, or search path to extend this set.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rustix::fs::{Access, access};

pub(super) struct Runtime {
    pub bash: &'static str,
    pub nu: &'static str,
    pub bwrap: &'static str,
    pub loader: &'static str,
    output: &'static str,
}

pub(super) const RUNTIME: Option<Runtime> = match (
    option_env!("MCBTODO_NIX_BASH"),
    option_env!("MCBTODO_NIX_NU"),
    option_env!("MCBTODO_NIX_BWRAP"),
    option_env!("MCBTODO_NIX_LOADER"),
    option_env!("MCBTODO_NIX_OUTPUT"),
) {
    (None, None, None, None, None) => None,
    (Some(bash), Some(nu), Some(bwrap), Some(loader), Some(output)) => Some(Runtime {
        bash,
        nu,
        bwrap,
        loader,
        output,
    }),
    _ => panic!("incomplete Nix sandbox inputs"),
};

impl Runtime {
    pub(super) fn verify_core(&self, path: &Path) -> Result<()> {
        ensure!(
            path == Path::new(self.output).join("bin/mcbtodo"),
            "unexpected Nix relay image"
        );
        check_store_file(path)?;
        access(path, Access::EXEC_OK).context("Nix relay is not executable")
    }

    pub(super) fn executable(&self, path: &Path) -> Result<PathBuf> {
        ensure!(
            [self.bash, self.nu, self.bwrap, self.loader]
                .iter()
                .any(|p| Path::new(p) == path),
            "unexpected Nix sandbox executable: {}",
            path.display()
        );
        check_store_file(path)?;
        Ok(path.to_owned())
    }

    pub(super) fn libraries(&self) -> Result<Libraries> {
        let list = Path::new(self.output).join("share/mcbtodo/sandbox-libraries");
        check_store_file(&list)?;
        Ok(Libraries(fs::read_to_string(list)?))
    }
}

pub(super) struct Libraries(String);

impl Libraries {
    pub(super) fn resolve(&self, name: &str, path: &Path) -> Result<PathBuf> {
        let real = path.canonicalize()?;
        ensure!(
            self.contains(name, &real),
            "unexpected Nix sandbox dependency: {name} => {}",
            real.display()
        );
        check_store_file(&real)?;
        Ok(real)
    }

    fn contains(&self, name: &str, real: &Path) -> bool {
        self.0.lines().any(|line| {
            line.split_once(' ')
                .is_some_and(|(soname, path)| name == soname && real == Path::new(path))
        })
    }
}

// Only call this after matching a pinned file. A multi-user store can be
// group-writable and sticky. Its individual outputs must be root-owned and
// protected, as must every directory between an output and its file.
fn check_store_file(path: &Path) -> Result<()> {
    let store = Path::new("/nix/store");
    ensure!(
        path.starts_with(store) && path.canonicalize()? == path,
        "expected a canonical Nix store file: {}",
        path.display()
    );
    for entry in path.ancestors() {
        let meta = fs::symlink_metadata(entry)
            .with_context(|| format!("checking Nix runtime path {}", entry.display()))?;
        ensure!(
            protected(entry, meta.uid(), meta.mode())
                && if entry == path {
                    meta.is_file() && meta.mode() & 0o6000 == 0
                } else {
                    meta.is_dir()
                },
            "unprotected Nix runtime path: {}",
            entry.display()
        );
    }
    Ok(())
}

fn protected(path: &Path, uid: u32, mode: u32) -> bool {
    uid == 0 && (mode & 0o022 == 0 || (path == Path::new("/nix/store") && mode & 0o1002 == 0o1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sticky_store_root_may_be_group_writable() {
        let store = Path::new("/nix/store");
        assert!(protected(store, 0, 0o1775));
        assert!(protected(&store.join("output"), 0, 0o555));
        assert!(!protected(store, 65534, 0o555));
        assert!(!protected(store, 0, 0o775));
        assert!(!protected(store, 0, 0o1777));
        assert!(!protected(&store.join("output"), 0, 0o1775));
        assert!(!protected(&store.join("lib"), 1000, 0o555));
    }

    #[test]
    fn store_membership_does_not_authorize_a_library_or_executable() {
        let libraries = Libraries("libc.so.6 /nix/store/pinned/lib/libc.so.6\n".into());
        let real = Path::new("/nix/store/pinned/lib/libc.so.6");
        assert!(libraries.contains("libc.so.6", real));
        assert!(!libraries.contains("libz.so", real));
        assert!(!libraries.contains("libc.so.6", Path::new("/nix/store/other/lib/libc.so.6")));
        assert!(!libraries.contains("libc.so.6", Path::new("/lib/libc.so.6")));
        let runtime = Runtime {
            bash: "/nix/store/bash/bin/bash",
            nu: "/nix/store/nu/bin/nu",
            bwrap: "/nix/store/bwrap/bin/bwrap",
            loader: "/nix/store/glibc/lib/ld.so",
            output: "/nix/store/mcbtodo",
        };
        let unexpected = Path::new("/nix/store/other/bin/bash");
        assert!(
            runtime
                .executable(unexpected)
                .unwrap_err()
                .to_string()
                .contains("unexpected")
        );
        assert!(runtime.verify_core(Path::new("/usr/bin/mcbtodo")).is_err());
        assert!(check_store_file(Path::new("/usr/bin/bash")).is_err());
    }
}
