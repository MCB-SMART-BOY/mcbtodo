//! Six disposable Linux guests. The release office and QA control separate
//! workspaces. Only QEMU inherits the anonymous point-to-point endpoints.
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    mount::{MountFlags, mount},
};
use std::{
    env,
    fs::{self, File, Permissions},
    io::Write,
    os::fd::AsRawFd,
    os::unix::{
        fs::{PermissionsExt, chown},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

// (server, member). Position + 1 is the private /30 subnet number.
const LINKS: [(u8, u8); 6] = [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (5, 4)];

// PID 1 has no procfs yet. Only the initramfs has both of these hard links.
pub(crate) fn guest_entry() -> Option<Result<()>> {
    let name = env::args_os().next()?;
    if name == "/init" && std::process::id() == 1 && Path::new("/bin/crew-test").is_file() {
        return Some(init());
    }
    if name == "/bin/crew-test" && env::args_os().len() == 1 && Path::new("/init").is_file() {
        return Some(node().and_then(crate::journeys::crew::run));
    }
    None
}

fn node() -> Result<u8> {
    let id = fs::read_to_string("/proc/cmdline")?
        .split_whitespace()
        .find_map(|s| s.strip_prefix("crew.node="))
        .context("missing guest number")?
        .parse::<u8>()?;
    ensure!(id < 6);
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
    // Keep every link alive until the host has all six independent results.
    loop {
        thread::park()
    }
}

fn start_crew(node: u8, out: &mut File) -> Result<()> {
    let mut links = 0;
    for nic in fs::read_dir("/sys/class/net")? {
        let nic = nic?;
        // Device enumeration order can change. The MAC identifies the link.
        let mac = fs::read_to_string(nic.path().join("address"))?;
        let Some(addr) = mac.strip_prefix("02:77:00:00:") else {
            continue;
        };
        let link = u8::from_str_radix(&addr[..2], 16)?;
        let (server, client) = LINKS[usize::from(link) - 1];
        ensure!(node == server || node == client);
        let host = if node == server { 1 } else { 2 };
        let name = nic.file_name().into_string().unwrap();
        let cidr = format!("10.77.{link}.{host}/30");
        for args in [
            &["addr", "add", &cidr, "dev", &name][..],
            &["link", "set", &name, "up"],
        ] {
            ensure!(
                Command::new("/bin/ip")
                    .args(args)
                    .stderr(out.try_clone()?)
                    .status()?
                    .success(),
                "configuring {name}"
            );
        }
        links += 1;
    }
    ensure!(
        links
            == LINKS
                .iter()
                .filter(|&&(a, b)| a == node || b == node)
                .count(),
        "node {node} saw {links} links"
    );
    fs::set_permissions("/tmp", Permissions::from_mode(0o1777))?;
    fs::create_dir_all("/dev/shm")?;
    fs::set_permissions("/dev/shm", Permissions::from_mode(0o1777))?;
    let uid = 1000 + u32::from(node);
    let home = format!("/tmp/home-{uid}");
    fs::create_dir(&home)?;
    chown(&home, Some(uid), Some(uid))?;
    fs::set_permissions(&home, Permissions::from_mode(0o700))?;
    writeln!(out, "guest {node} uid={uid} links={links}")?;
    let status = Command::new("/bin/crew-test")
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
        .status()?;
    ensure!(status.success(), "crew {node} failed {status}");
    Ok(())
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

fn image(tmp: &Path, bin: &Path) -> Result<PathBuf> {
    let root = tmp.join("rd");
    for d in ["bin", "proc", "sys", "tmp", "dev"] {
        fs::create_dir_all(root.join(d))?;
    }
    install(&root, Path::new("/proc/self/exe"), "init")?;
    fs::hard_link(root.join("init"), root.join("bin/crew-test"))?;
    install(&root, Path::new("/usr/bin/ip"), "bin/ip")?;
    install(&root, &bin.join("mcbtodo"), "bin/mcbtodo")?;
    let image = tmp.join("initramfs.cpio");
    let files = Command::new("find")
        .args([".", "-print0"])
        .current_dir(&root)
        .output()?;
    ensure!(files.status.success());
    let mut archive = Command::new("cpio")
        .args(["-o", "-0", "--quiet", "-H", "newc", "--owner=0:0"])
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(File::create(&image)?)
        .spawn()?;
    archive.stdin.take().unwrap().write_all(&files.stdout)?;
    ensure!(archive.wait()?.success(), "archiving initramfs");
    Ok(image)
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
    let initrd = image(tmp.path(), bin)?;
    let mut fleet = Fleet(vec![]);
    let mut wires: [Vec<_>; 6] = std::array::from_fn(|_| Vec::new());
    for (index, (server, peer)) in LINKS.into_iter().enumerate() {
        let (a, b) = UnixStream::pair()?;
        wires[usize::from(server)].push((index + 1, a));
        wires[usize::from(peer)].push((index + 1, b));
    }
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
            .arg(&initrd)
            .arg("-append")
            .arg(format!(
                "console=ttyAMA0 rdinit=/init rootfstype=ramfs panic=-1 quiet crew.node={node}"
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
        fleet
            .0
            .push(vm.spawn().context("starting qemu-system-aarch64")?);
        drop(ports);
    }
    eprintln!("Booted six isolated QEMU guests with {}", kernel.display());
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut done = vec![false; fleet.0.len()];
    loop {
        for (node, child) in fleet.0.iter_mut().enumerate() {
            let bytes = fs::read(serial(node))?;
            let log = String::from_utf8_lossy(&bytes);
            if let Some(status) = child.try_wait()? {
                bail!("VM {node} exited unexpectedly ({status})\n{log}");
            }
            if done[node] {
                continue;
            }
            if log.lines().any(|line| line.starts_with("CREW_EXIT=1")) || Instant::now() >= deadline
            {
                bail!("VM {node} failed or timed out\n{log}");
            }
            if log.lines().any(|line| line == "CREW_EXIT=0") {
                eprint!("{log}");
                done[node] = true;
            }
        }
        if done.iter().all(|v| *v) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
}
