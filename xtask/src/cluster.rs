//! Ten disposable Linux guests, two independent authorities, eleven OS users.
//! Only QEMU inherits the anonymous point-to-point endpoints.
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    mount::{MountFlags, mount},
};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File, Permissions},
    io::Write,
    os::fd::AsRawFd,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MACHINES: usize = 10;
const LOCAL: u8 = MACHINES as u8; // Second OS account on VM 0, using loopback.

// (/30 subnet, server, member). The same map drives QEMU, Linux and TLS SANs.
fn links() -> impl Iterator<Item = (u8, u8, u8)> {
    (1..LOCAL)
        .map(|n| (n, 0, n))
        .chain([4, 6, 7, 8].into_iter().map(|n| (10 + n, 5, n)))
}

fn accounts(node: u8) -> impl Iterator<Item = u8> {
    std::iter::once(node).chain((node == 0).then_some(LOCAL))
}

fn uid(account: u8) -> u32 {
    if account == LOCAL {
        2000
    } else {
        1000 + u32::from(account)
    }
}

fn home(account: u8) -> String {
    format!("tmp/home-{}", uid(account))
}

// PID 1 has no procfs yet. Only the initramfs has both of these hard links.
pub(crate) fn guest_entry() -> Option<Result<()>> {
    let name = env::args_os().next()?;
    if name == "/init" && std::process::id() == 1 && Path::new("/bin/crew-test").is_file() {
        return Some(init());
    }
    if name == "/bin/crew-test" && Path::new("/init").is_file() {
        return Some(node().and_then(|node| {
            let account: u8 = env::args()
                .nth(1)
                .context("missing crew account")?
                .parse()?;
            ensure!(accounts(node).any(|a| a == account));
            crate::journeys::crew::run(account)
        }));
    }
    None
}

fn node() -> Result<u8> {
    let id = fs::read_to_string("/proc/cmdline")?
        .split_whitespace()
        .find_map(|s| s.strip_prefix("crew.node="))
        .context("missing guest number")?
        .parse::<u8>()?;
    ensure!(usize::from(id) < MACHINES);
    Ok(id)
}

fn init() -> Result<()> {
    mount("devtmpfs", "/dev", "devtmpfs", MountFlags::empty(), None)?;
    let mut out = File::create("/dev/console")?;
    mount("proc", "/proc", "proc", MountFlags::empty(), None)?;
    mount("sysfs", "/sys", "sysfs", MountFlags::empty(), None)?;
    match start_crew(node()?, &mut out) {
        Ok(()) => writeln!(out, "CREW_EXIT=0")?,
        Err(e) => writeln!(out, "CREW_EXIT=1 {e:#}")?,
    }
    // Keep every link alive until the host has all independent results.
    loop {
        thread::park()
    }
}

fn start_crew(node: u8, out: &mut File) -> Result<()> {
    // The minimal guest may lack an RTC driver. Seed its clock after
    // issuance so rustls verifies both validity bounds normally.
    use rustix::time::{ClockId, Timespec, clock_settime};
    let seconds = fs::read_to_string("/proc/cmdline")?
        .split_whitespace()
        .find_map(|s| s.strip_prefix("crew.time="))
        .context("missing guest clock")?
        .parse()?;
    clock_settime(
        ClockId::Realtime,
        Timespec {
            tv_sec: seconds,
            tv_nsec: 0,
        },
    )?;
    // No host filesystem is needed. In particular /bin must be part of the
    // unpacked initramfs, with no bind mounts over it or individual binaries.
    for line in fs::read_to_string("/proc/self/mountinfo")?.lines() {
        let (mount, source) = line.split_once(" - ").context("malformed mountinfo")?;
        let target = mount.split_whitespace().nth(4);
        let kind = source.split_whitespace().next();
        ensure!(
            matches!(
                (target, kind),
                (Some("/"), Some("rootfs" | "ramfs"))
                    | (Some("/dev"), Some("devtmpfs"))
                    | (Some("/sys"), Some("sysfs"))
                    | (Some("/proc"), Some("proc"))
            ),
            "unexpected guest mount: {line}"
        );
    }
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    writeln!(out, "BOOT {node} {}", boot.trim())?;
    let ip = |args: &[&str]| -> Result<()> {
        ensure!(
            Command::new("/bin/ip")
                .args(args)
                .stderr(out.try_clone()?)
                .status()?
                .success(),
            "ip {args:?}"
        );
        Ok(())
    };
    ip(&["link", "set", "lo", "up"])?;
    let mut count = 0;
    for nic in fs::read_dir("/sys/class/net")? {
        let nic = nic?;
        // Device enumeration order can change. The MAC identifies the link.
        let mac = fs::read_to_string(nic.path().join("address"))?;
        let Some(addr) = mac.strip_prefix("02:77:00:00:") else {
            continue;
        };
        let link = u8::from_str_radix(&addr[..2], 16)?;
        let (_, server, client) = links()
            .find(|l| l.0 == link)
            .context("unknown guest link")?;
        ensure!(node == server || node == client);
        let host = if node == server { 1 } else { 2 };
        let name = nic.file_name().into_string().unwrap();
        let cidr = format!("10.77.{link}.{host}/30");
        ip(&["addr", "add", &cidr, "dev", &name])?;
        ip(&["link", "set", &name, "up"])?;
        count += 1;
    }
    ensure!(
        count == links().filter(|&(_, a, b)| a == node || b == node).count(),
        "node {node} saw {count} links"
    );
    fs::set_permissions("/tmp", Permissions::from_mode(0o1777))?;
    fs::create_dir_all("/dev/shm")?;
    fs::set_permissions("/dev/shm", Permissions::from_mode(0o1777))?;
    writeln!(out, "guest {node} links={count}")?;
    let mut children = Vec::new();
    for account in accounts(node) {
        children.push((account, spawn_account(account, out)?));
    }
    while !children.is_empty() {
        for i in (0..children.len()).rev() {
            if let Some(status) = children[i].1.try_wait()? {
                let (account, _) = children.swap_remove(i);
                ensure!(status.success(), "crew {account} failed {status}");
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn spawn_account(account: u8, out: &mut File) -> Result<Child> {
    let uid = uid(account);
    let home = Path::new("/").join(home(account));
    let dir = fs::metadata(&home)?;
    ensure!(
        dir.uid() == uid && dir.mode() & 0o777 == 0o700,
        "home for uid {uid}"
    );
    if matches!(account, 0 | 5) {
        let key = fs::symlink_metadata(home.join("tls.key"))?;
        ensure!(
            key.is_file() && key.nlink() == 1 && key.uid() == uid && key.mode() & 0o777 == 0o600,
            "TLS key for uid {uid}"
        );
    }
    writeln!(out, "crew {account} uid={uid}")?;
    Ok(Command::new("/bin/crew-test")
        .arg(account.to_string())
        .env_clear()
        .env("PATH", "/bin")
        .env("HOME", &home)
        .env("TZ", "UTC")
        .env("LANG", "C")
        .current_dir(&home)
        .uid(uid)
        .gid(uid)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out.try_clone()?)
        .spawn()?)
}

fn install(root: &Path, source: &Path, relative: &str) -> Result<()> {
    let dst = root.join(relative);
    fs::copy(source, &dst).with_context(|| format!("copying {}", source.display()))?;
    fs::set_permissions(&dst, Permissions::from_mode(0o755))?;
    // Only strip guest copies. A debug build can exceed the guest memory.
    ensure!(
        Command::new("strip")
            .arg("--strip-debug")
            .arg(&dst)
            .status()?
            .success()
    );
    let libs = Command::new("ldd").arg(&dst).env("LC_ALL", "C").output()?;
    ensure!(libs.status.success(), "ldd {}", source.display());
    for path in String::from_utf8(libs.stdout)?
        .split_whitespace()
        .filter(|s| s.starts_with('/'))
    {
        let target = root.join(path.trim_start_matches('/'));
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(path, target)?;
    }
    Ok(())
}

// Each authority issues its own one-day leaf. CA keys stay on the host.
pub(crate) fn certificates(tmp: &Path, account: u8, home: &Path) -> Result<PathBuf> {
    let ca = tmp.join(format!("ca-{account}.pem"));
    let key = tmp.join(format!("ca-{account}.key"));
    let mut sans = String::from("subjectAltName=IP:127.0.0.1");
    for (link, _, _) in links().filter(|l| l.1 == account) {
        sans.push_str(&format!(",IP:10.77.{link}.1"));
    }
    for issuer in [true, false] {
        let mut req = Command::new("openssl");
        req.args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-noenc",
            "-sha256",
            "-days",
            "1",
            "-subj",
        ]);
        if issuer {
            req.arg(format!("/CN=MCB crew CA {account}"))
                .args([
                    "-addext",
                    "basicConstraints=critical,CA:TRUE",
                    "-addext",
                    "keyUsage=critical,keyCertSign,cRLSign",
                ])
                .arg("-keyout")
                .arg(&key)
                .arg("-out")
                .arg(&ca);
        } else {
            req.arg(format!("/CN=MCB crew {account}"))
                .args([
                    "-addext",
                    "basicConstraints=critical,CA:FALSE",
                    "-addext",
                    "keyUsage=critical,digitalSignature",
                    "-addext",
                    "extendedKeyUsage=serverAuth",
                    "-addext",
                    &sans,
                ])
                .arg("-CA")
                .arg(&ca)
                .arg("-CAkey")
                .arg(&key)
                .arg("-keyout")
                .arg(home.join("tls.key"))
                .arg("-out")
                .arg(home.join("tls.crt"));
        }
        let result = req
            .output()
            .context("issuing test certificates with OpenSSL")?;
        ensure!(
            result.status.success(),
            "OpenSSL: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fs::set_permissions(home.join("tls.key"), Permissions::from_mode(0o600))?;
    Ok(ca)
}

// newc preserves directory modes, including "." and the loader's ancestors.
// Only the shared tree is root-owned in the guest. Leave private homes alone.
fn shared_directory_modes(dir: &Path) -> Result<()> {
    fs::set_permissions(dir, Permissions::from_mode(0o755))?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            shared_directory_modes(&entry.path())?;
        }
    }
    Ok(())
}

fn images(tmp: &Path, bin: &Path) -> Result<Vec<PathBuf>> {
    let root = tmp.join("rd");
    for d in ["bin", "proc", "sys", "tmp", "dev"] {
        fs::create_dir_all(root.join(d))?;
    }
    install(&root, Path::new("/proc/self/exe"), "init")?;
    fs::hard_link(root.join("init"), root.join("bin/crew-test"))?;
    install(&root, Path::new("/usr/bin/ip"), "bin/ip")?;
    install(&root, &bin.join("mcbtodo"), "bin/mcbtodo")?;
    shared_directory_modes(&root)?;
    let base = tmp.join("base.cpio");
    archive(&root, ".", 0, File::create(&base)?)?;
    // Linux unpacks concatenated initramfs members. Compress the shared
    // binaries once and align the following uncompressed newc header.
    ensure!(
        Command::new("gzip")
            .args(["-1", "-n"])
            .arg(&base)
            .status()
            .context("compressing the common initramfs with gzip")?
            .success(),
        "gzip failed for the common initramfs"
    );
    let base = tmp.join("base.cpio.gz");
    let compressed = File::options().write(true).open(&base)?;
    compressed.set_len(compressed.metadata()?.len().next_multiple_of(4))?;

    // Provision offline. Only the recipient's home is appended to each VM,
    // with ownership encoded in newc so the host never needs root privileges.
    let private = tmp.join("accounts");
    let homes: Vec<_> = (0..=LOCAL).map(|n| private.join(home(n))).collect();
    for dir in &homes {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    }
    let ca_a = certificates(tmp, 0, &homes[0])?;
    let ca_b = certificates(tmp, 5, &homes[5])?;
    crate::journeys::crew::provision(bin, &homes, &ca_a, &ca_b)?;
    let mut images = Vec::new();
    for node in 0..LOCAL {
        let path = tmp.join(format!("guest-{node}.cpio"));
        fs::copy(&base, &path)?;
        let file = File::options().append(true).open(&path)?;
        for account in accounts(node) {
            archive(&private, &home(account), uid(account), file.try_clone()?)?;
        }
        images.push(path);
    }
    Ok(images)
}

fn archive(root: &Path, subtree: &str, owner: u32, file: File) -> Result<()> {
    let files = Command::new("find")
        .args([subtree, "-print0"])
        .current_dir(root)
        .output()?;
    ensure!(files.status.success());
    let mut archive = Command::new("cpio")
        .args(["-o", "-0", "--quiet", "-H", "newc"])
        .arg(format!("--owner={owner}:{owner}"))
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(file)
        .spawn()?;
    archive.stdin.take().unwrap().write_all(&files.stdout)?;
    ensure!(archive.wait()?.success(), "archiving initramfs");
    Ok(())
}

struct Fleet(Vec<Child>);
impl Drop for Fleet {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(crate) fn run(bin: &Path) -> Result<()> {
    ensure!(
        cfg!(target_arch = "aarch64"),
        "cluster requires native Linux aarch64 binaries"
    );
    let kernel = match env::var_os("MCB_CLUSTER_KERNEL") {
        Some(path) => PathBuf::from(path),
        None => Path::new("/usr/lib/modules")
            .join(fs::read_to_string("/proc/sys/kernel/osrelease")?.trim())
            .join("vmlinuz"),
    };
    ensure!(
        kernel.is_file(),
        "select an ARM64 Linux image with MCB_CLUSTER_KERNEL"
    );
    let tmp = crate::journeys::private_dir(&env::temp_dir())?;
    let initrds = images(tmp.path(), bin)?;
    let host_bin = bin.canonicalize()?.to_string_lossy().into_owned();
    let mut fleet = Fleet(vec![]);
    let mut wires: [Vec<_>; MACHINES] = std::array::from_fn(|_| Vec::new());
    for (link, server, peer) in links() {
        let (a, b) = UnixStream::pair()?;
        wires[usize::from(server)].push((link, a));
        wires[usize::from(peer)].push((link, b));
    }
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let serial = |node| tmp.path().join(format!("node-{node}.log"));
    for (node, ports) in wires.into_iter().enumerate() {
        let log = File::create(serial(node))?;
        let mut vm = Command::new("qemu-system-aarch64");
        vm.args(["-nodefaults", "-no-user-config", "-no-reboot"])
            .args([
                "-machine",
                "virt,accel=tcg",
                "-cpu",
                "cortex-a72",
                "-m",
                "768M",
                "-smp",
                "1",
            ])
            .args(["-display", "none", "-monitor", "none", "-serial", "stdio"])
            .arg("-kernel")
            .arg(&kernel)
            .arg("-initrd")
            .arg(&initrds[node])
            .arg("-append")
            .arg(format!(
                "console=ttyAMA0 rdinit=/init rootfstype=ramfs panic=-1 quiet crew.node={node} crew.time={timestamp}"
            ))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        for (link, fd) in &ports {
            vm.arg("-netdev")
                .arg(format!("socket,id=wire{link},fd={}", fd.as_raw_fd()))
                .arg("-device")
                .arg(format!(
                    "virtio-net-device,netdev=wire{link},mac=02:77:00:00:{link:02x}:{node:02x}"
                ));
            // Single-threaded launcher. Expose just this guest's endpoints
            // for one spawn, then immediately close our copies.
            fcntl_setfd(fd, FdFlags::empty())?;
        }
        ensure!(
            vm.get_args()
                .all(|arg| !arg.to_string_lossy().contains(&host_bin)),
            "guest must boot from its own image without the host binary directory"
        );
        fleet
            .0
            .push(vm.spawn().context("starting qemu-system-aarch64")?);
        drop(ports);
    }
    eprintln!(
        "Booted {MACHINES} isolated QEMU guests with {}",
        kernel.display()
    );
    let result = wait_for_crew(&mut fleet, serial);
    // Report every participant together. A client EOF can be a consequence
    // of a different guest's failure.
    let mut logs = Vec::new();
    for node in 0..MACHINES {
        let bytes = fs::read(serial(node))?;
        let log = String::from_utf8_lossy(&bytes).into_owned();
        eprintln!("--- VM {node} ---\n{log}");
        logs.push(log);
    }
    result?;
    verify_ids(&logs)
}

fn verify_ids(logs: &[String]) -> Result<()> {
    let mut boots = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for (node, log) in logs.iter().enumerate() {
        let node = node as u8;
        let mut booted = false;
        let mut pending: BTreeSet<_> = accounts(node).collect();
        for line in log.lines() {
            let mut words = line.split_ascii_whitespace();
            let Some(kind @ ("BOOT" | "WORKSPACE")) = words.next() else {
                continue;
            };
            let account: u8 = words.next().context("missing account")?.parse()?;
            let id = words.next().context("missing ID")?.to_ascii_lowercase();
            ensure!(
                words.next().is_none()
                    && id.len() == 36
                    && id
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }),
                "invalid {kind} ID on VM {node}"
            );
            if kind == "BOOT" {
                ensure!(
                    account == node && !booted && boots.insert(id),
                    "wrong or duplicate boot ID on VM {node}"
                );
                booted = true;
            } else {
                ensure!(
                    pending.remove(&account) && roots.insert(id),
                    "wrong or duplicate workspace for account {account} on VM {node}"
                );
            }
        }
        ensure!(
            booted && pending.is_empty(),
            "missing boot or workspace IDs on VM {node}"
        );
    }
    ensure!(boots.len() == MACHINES && roots.len() == MACHINES + 1);
    eprintln!(
        "Verified {} distinct boots and {} distinct workspace roots",
        boots.len(),
        roots.len()
    );
    Ok(())
}

fn wait_for_crew(fleet: &mut Fleet, serial: impl Fn(usize) -> PathBuf) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(360);
    let mut done = vec![false; fleet.0.len()];
    loop {
        for (node, child) in fleet.0.iter_mut().enumerate() {
            if let Some(status) = child.try_wait()? {
                bail!("VM {node} exited unexpectedly ({status})");
            }
            if done[node] {
                continue;
            }
            let bytes = fs::read(serial(node))?;
            let log = String::from_utf8_lossy(&bytes);
            ensure!(
                !log.lines().any(|line| line.starts_with("CREW_EXIT=1")),
                "VM {node} failed"
            );
            if log.lines().any(|line| line == "CREW_EXIT=0") {
                done[node] = true;
            }
        }
        if done.iter().all(|v| *v) {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "guest timeout after 360 seconds");
        thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn restrictive_staging_modes_do_not_block_guest_accounts() -> Result<()> {
    let tmp = crate::journeys::private_dir(&env::temp_dir())?;
    let root = tmp.path().join("rd");
    let private = tmp.path().join("accounts").join(home(0));
    fs::create_dir_all(&private)?;
    fs::set_permissions(&private, Permissions::from_mode(0o700))?;
    let key = private.join("tls.key");
    File::create(&key)?.set_permissions(Permissions::from_mode(0o600))?;

    // Model umask 077 without changing the process-wide mask in a test.
    let dirs = ["", "bin", "usr", "usr/lib", "usr/lib/aarch64-linux-gnu"];
    for dir in dirs {
        fs::create_dir(root.join(dir))?;
        fs::set_permissions(root.join(dir), Permissions::from_mode(0o700))?;
    }
    shared_directory_modes(&root)?;
    for dir in dirs {
        assert_eq!(fs::metadata(root.join(dir))?.mode() & 0o777, 0o755);
    }
    assert_eq!(tmp.path().metadata()?.mode() & 0o777, 0o700);
    assert_eq!(private.metadata()?.mode() & 0o777, 0o700);
    assert_eq!(key.metadata()?.mode() & 0o777, 0o600);
    Ok(())
}
