//! Native CLI builds only. Standalone library consumers choose their own target.
use anyhow::{Result, ensure};
use std::{
    io::{self, Read},
    path::Path,
};

const MAJOR: u32 = 27;

#[cfg(target_os = "macos")]
pub(crate) fn configure(build: &mut std::process::Command) -> Result<()> {
    use std::{env::consts::ARCH, process::Command};
    let read = |tool: &str, args: &[&str]| -> Result<String> {
        let output = Command::new(tool).args(args).output()?;
        ensure!(output.status.success(), "{tool} {args:?} failed");
        let value = String::from_utf8(output.stdout)?.trim().to_string();
        eprintln!("{tool} {} -> {value}", args.join(" "));
        Ok(value)
    };
    check_host([
        ARCH,
        &read("uname", &["-m"])?,
        &read("sw_vers", &["-productVersion"])?,
        &read("xcodebuild", &["-version"])?,
        &read("xcrun", &["--sdk", "macosx", "--show-sdk-version"])?,
        &read("rustc", &["-vV"])?,
    ])?;
    build.env("MACOSX_DEPLOYMENT_TARGET", format!("{MAJOR}.0"));
    Ok(())
}

fn check_host([arch, machine, os, xcode, sdk, rust]: [&str; 6]) -> Result<()> {
    ensure!(
        arch == "aarch64"
            && machine == "arm64"
            && rust.lines().any(|l| l == "host: aarch64-apple-darwin"),
        "build the Mac CLI on native Apple Silicon with aarch64-apple-darwin Rust"
    );
    let current = |v: &str| {
        let mut parts = v.split('.');
        parts.next().and_then(|part| part.parse().ok()) == Some(MAJOR)
            && parts.all(|part| part.parse::<u32>().is_ok())
    };
    let version = xcode
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("Xcode "))
        .unwrap_or("");
    ensure!(
        current(os) && current(version) && current(sdk),
        "expected macOS, Xcode and macOS SDK {MAJOR}.x"
    );
    Ok(())
}

pub(crate) fn check_machine(exe: &Path) -> Result<()> {
    let sdk = inspect(io::BufReader::new(std::fs::File::open(exe)?))?;
    eprintln!(
        "{}: Mach-O arm64 macOS minos {MAJOR}.0 sdk {}.{}.{}",
        exe.display(),
        sdk >> 16,
        (sdk >> 8) & 255,
        sdk & 255
    );
    Ok(())
}

// Read the thin mach_header_64 and its bounded load commands before execution.
// A successful launch alone would also accept Intel binaries under Rosetta.
fn inspect(mut file: impl Read) -> Result<u32> {
    fn word(input: &mut impl Read) -> io::Result<u32> {
        let mut bytes = [0; 4];
        input.read_exact(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }
    ensure!(
        word(&mut file)? == 0xfeed_facf
            && word(&mut file)? == 0x0100_000c
            && word(&mut file)? == 0
            && word(&mut file)? == 2,
        "expected a thin arm64 Mach-O executable"
    );
    let count = word(&mut file)?;
    let bytes = word(&mut file)?;
    file.read_exact(&mut [0; 8])?; // flags and reserved
    let mut commands = file.take(bytes.into());
    let mut sdk = None;
    for _ in 0..count {
        let kind = word(&mut commands)?;
        ensure!(kind != 0x24, "unexpected legacy LC_VERSION_MIN_MACOSX");
        let size = word(&mut commands)?;
        ensure!(
            size >= 8 && size.is_multiple_of(8),
            "invalid Mach-O command size"
        );
        let mut body = commands.by_ref().take((size - 8).into());
        if kind == 0x32 {
            // LC_BUILD_VERSION
            ensure!(
                sdk.is_none() && size >= 24 && word(&mut body)? == 1,
                "expected one macOS build version"
            );
            ensure!(
                word(&mut body)? == MAJOR << 16,
                "expected minimum macOS {MAJOR}.0"
            );
            let version = word(&mut body)?;
            ensure!(version >> 16 == MAJOR, "expected macOS SDK {MAJOR}.x");
            ensure!(
                word(&mut body)? == (size - 24) / 8,
                "invalid Mach-O tool count"
            );
            sdk = Some(version);
        }
        io::copy(&mut body, &mut io::sink())?;
        ensure!(body.limit() == 0, "truncated Mach-O command");
    }
    ensure!(commands.limit() == 0, "invalid Mach-O command table");
    sdk.ok_or_else(|| anyhow::anyhow!("missing LC_BUILD_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_build_rejects_intel_translation_and_wrong_sdks() {
        let rust = "rustc\nhost: aarch64-apple-darwin\nrelease: stable";
        let valid = [
            "aarch64",
            "arm64",
            "27.0.1",
            "Xcode 27.1\nBuild version 27A9275",
            "27.0",
            rust,
        ];
        check_host(valid).unwrap();
        for (i, value) in [
            (0, "x86_64"),
            (1, "x86_64"),
            (2, "26.7"),
            (3, "Xcode 26.4"),
            (3, "Xcode 27.1 beta"),
            (4, "26.5"),
            (5, "host: x86_64-apple-darwin"),
        ] {
            let mut changed = valid;
            changed[i] = value;
            assert!(check_host(changed).is_err(), "{changed:?}");
        }
    }

    #[test]
    fn only_native_executables_with_the_exact_floor_can_ship() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("mcbtodo");
        let header = [0xfeed_facf, 0x0100_000c, 0, 2, 2, 40, 0, 0];
        let source = [0x2a, 16, 0, 0]; // LC_SOURCE_VERSION
        let build = [0x32, 24, 1, 27 << 16, 27 << 16, 0];
        let valid = [header.as_slice(), &source, &build].concat();
        let check = |data: &[u32]| -> Result<()> {
            std::fs::write(
                &file,
                data.iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>(),
            )?;
            check_machine(&file)
        };
        check(&valid)?;
        for (index, value) in [
            (0, 0xbeba_feca),
            (1, 0x0100_0007),
            (2, 2),
            (3, 6),
            (4, 1),
            (5, 24),
            (8, 0x24), // old LC_VERSION_MIN_MACOSX alongside LC_BUILD_VERSION
            (9, 0),
            (12, 0x24),
            (13, 16),
            (14, 2),
            (15, 26 << 16),
            (15, (27 << 16) + 1),
            (16, 26 << 16),
            (17, 1),
        ] {
            let mut changed = valid.clone();
            changed[index] = value;
            assert!(
                check(&changed).is_err(),
                "accepted word {index} = {value:#x}"
            );
        }
        assert!(check(&valid[..17]).is_err());
        Ok(())
    }
}
