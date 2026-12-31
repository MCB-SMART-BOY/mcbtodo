//! One signed GPUI build on a fresh, disposable GitHub-hosted emulator.
mod ime;
mod startup;

use ime::{Fixture, IME, IME_PACKAGE};

use std::{
    env, fs,
    io::Write,
    net::TcpListener,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

const REPO: &str = "MCB-SMART-BOY/mcbtodo";
pub(crate) const PACKAGE: &str = "io.github.mcbsmartboy.mcbtodo";
const GPUI: &str = "dev.gpui.mobile.GpuiActivity";
pub(crate) const SIGNER: &str = "7c42cc2b276e001133a710b4742d1901f5a9aa4fba2fd083fe21de22df26b278";
const IMAGE: &str = "system-images;android-35;google_apis;x86_64";
const SERIAL: &str = "emulator-5554";
const ARCHIVE_NAME: &str = "mcbtodo-backup.tar";
const ARCHIVE_PATH: &str = "/sdcard/Download/mcbtodo-backup.tar";
// Current signed GPUI candidate, independent of the core package version.
pub(crate) const VERSION: &str = "0.17.2";
pub(crate) const VERSION_CODE: &str = "12";
const FIRST_ITEM: &str = "Meros-Offline";
const SECOND_ITEM: &str = "GPUI-Offline-After";
const WIDTH: usize = 720;
const HEIGHT: usize = 1348;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Numeric GitHub release asset ID, used to label the evidence.
    #[arg(long)]
    asset_id: String,
    /// Expected SHA-256 of the candidate staged by the authenticated download step.
    #[arg(long)]
    sha256: String,
}

fn decimal(id: &str) -> bool {
    (1..=19).contains(&id.len()) && !id.starts_with('0') && id.bytes().all(|n| n.is_ascii_digit())
}

fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_job(get: impl Fn(&str) -> Option<String>, args: &Args) -> Result<()> {
    ensure!(decimal(&args.asset_id), "invalid asset ID");
    ensure!(is_digest(&args.sha256), "invalid candidate digest");
    for (var, expected) in [
        ("GITHUB_ACTIONS", "true"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("RUNNER_OS", "Linux"),
        ("RUNNER_ARCH", "X64"),
        ("GITHUB_EVENT_NAME", "workflow_dispatch"),
        ("GITHUB_REPOSITORY", REPO),
        ("RUNNER_TEMP", "/home/runner/work/_temp"),
        ("ASSET_ID", &args.asset_id),
        ("EXPECTED_SHA256", &args.sha256),
    ] {
        ensure!(
            get(var).as_deref() == Some(expected),
            "dedicated GitHub job required ({var})"
        );
    }
    let workflow = format!("{REPO}/.github/workflows/android-device.yml@refs/heads/main");
    ensure!(
        get("GITHUB_WORKFLOW_REF").as_deref() == Some(workflow.as_str()),
        "unexpected workflow"
    );
    for key in ["GITHUB_TOKEN", "GH_TOKEN", "RELEASE_TOKEN"] {
        ensure!(get(key).is_none(), "remove {key} before running the test");
    }
    Ok(())
}

fn private(path: &Path) -> Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    ensure!(
        path.canonicalize()? == path
            && meta.uid() == fs::metadata("/proc/self")?.uid()
            && meta.mode() & 0o077 == 0,
        "unsafe staging path {}",
        path.display()
    );
    Ok(meta)
}

fn check_digest(path: &Path, sha: &str) -> Result<()> {
    let meta = private(path)?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && (1..=536870912).contains(&meta.len()),
        "unexpected APK file"
    );
    ensure!(
        crate::engineering::digest(path)?.eq_ignore_ascii_case(sha),
        "GPUI APK SHA-256 mismatch"
    );
    Ok(())
}

fn check_signer(certs: &str, expected: &str) -> Result<()> {
    let mut digests = certs.lines().filter_map(|line| {
        line.split_once("certificate SHA-256 digest: ")
            .map(|(_, sha)| sha)
    });
    ensure!(
        certs.lines().any(|s| s == "Number of signers: 1")
            && certs
                .lines()
                .any(|s| s.starts_with("Verified using v2 scheme ") && s.ends_with(": true"))
            && digests.next() == Some(expected)
            && digests.all(|s| s == expected),
        "unexpected APK signer"
    );
    Ok(())
}

pub(crate) fn check_identity(badging: &str, certs: &str) -> Result<()> {
    check_signer(certs, SIGNER)?;
    for expected in [
        format!("package: name='{PACKAGE}' versionCode='{VERSION_CODE}' versionName='{VERSION}'"),
        format!("launchable-activity: name='{GPUI}'"),
    ] {
        ensure!(
            badging.lines().any(|s| s.starts_with(&expected)),
            "missing {expected}"
        );
    }
    ensure!(
        [
            "minSdkVersion:'26'",
            "targetSdkVersion:'37'",
            "native-code: 'arm64-v8a' 'x86_64'"
        ]
        .iter()
        .all(|expected| badging.lines().any(|s| s == *expected))
            && !badging.contains("application-debuggable")
            && !badging.contains("testOnly=")
            && badging
                .lines()
                .filter(|line| line.starts_with("uses-permission")
                    || line.starts_with("uses-implied-permission"))
                .eq(["uses-permission: name='android.permission.POST_NOTIFICATIONS'"]),
        "expected the non-debuggable offline dual-ABI GPUI release"
    );
    Ok(())
}

// Keep the physical framebuffer and logical display aligned. A window-manager override
// alone may letterbox the content on the Pixel 6 profile's taller native screen.
fn display_config(ini: &str) -> String {
    let size = format!("{WIDTH}x{HEIGHT}");
    let display = [
        ("hw.lcd.width", WIDTH.to_string()),
        ("hw.lcd.height", HEIGHT.to_string()),
        ("hw.lcd.density", "290".into()),
        ("skin.name", size.clone()),
        ("skin.path", size),
        ("skin.dynamic", "yes".into()),
    ];
    let mut result = String::new();
    for line in ini.lines() {
        if !line
            .split_once('=')
            .is_some_and(|(key, _)| display.iter().any(|(k, _)| *k == key.trim()))
        {
            result.push_str(line);
            result.push('\n');
        }
    }
    for (key, value) in display {
        result.push_str(&format!("{key}={value}\n"));
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Display {
    Portrait,
    Landscape,
}

impl Display {
    fn check_png(self, png: &[u8]) -> Result<()> {
        let (width, height) = match self {
            Self::Portrait => (WIDTH, HEIGHT),
            Self::Landscape => (HEIGHT, WIDTH),
        };
        ensure!(
            png.starts_with(b"\x89PNG\r\n\x1a\n")
                && png.get(16..20) == Some(&(width as u32).to_be_bytes())
                && png.get(20..24) == Some(&(height as u32).to_be_bytes()),
            "expected {self:?} screenshot, {width}x{height}"
        );
        Ok(())
    }
}

// Read Android's actual foreground record. A stopped activity still present in
// the task history is not evidence of a successful resume.
fn resumed(log: &str) -> Result<(&str, u32)> {
    let line = [
        "topResumedActivity=",
        "mResumedActivity:",
        "ResumedActivity:",
    ]
    .into_iter()
    .find_map(|prefix| log.lines().find_map(|s| s.trim().strip_prefix(prefix)))
    .context("no foreground activity")?;
    let mut fields = line
        .split_whitespace()
        .skip_while(|part| *part != "u0")
        .skip(1);
    let component = fields
        .next()
        .filter(|s| s.contains('/'))
        .context("missing foreground component")?;
    let task = fields
        .next()
        .and_then(|s| s.trim_end_matches('}').strip_prefix('t'))
        .context("missing foreground task")?
        .parse()?;
    Ok((component, task))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Instance {
    pid: u32,
    task: u32,
}

impl Instance {
    fn require(self, current: Self) -> Result<()> {
        ensure!(
            current == self,
            "GPUI was replaced during the lifecycle check: {self:?} -> {current:?}"
        );
        Ok(())
    }
}

struct Job {
    stage: PathBuf,
    sdk: PathBuf,
    java: PathBuf,
    name: String,
}

impl Job {
    fn create(args: &Args) -> Result<Self> {
        validate_job(|key| env::var(key).ok(), args)?;
        ensure!(env::consts::ARCH == "x86_64", "x86_64 runner required");
        let stage = Path::new(&env::var("RUNNER_TEMP")?).join("mcbtodo-android");
        ensure!(private(&stage)?.is_dir(), "missing staging directory");
        for dir in ["evidence", "home", "avd", "tmp", "android-user"] {
            fs::DirBuilder::new().mode(0o700).create(stage.join(dir))?;
        }
        let sdk = PathBuf::from(env::var("ANDROID_HOME")?);
        let java = PathBuf::from(env::var("JAVA_HOME")?);
        ensure!(
            sdk.is_absolute() && java.is_absolute(),
            "absolute SDK and JDK paths required"
        );
        // New unpredictable marker on every attempt, including retries of the same job.
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
        let name = format!("mcbtodo_{}", id.trim().replace('-', ""));
        Ok(Self {
            stage,
            sdk,
            java,
            name,
        })
    }

    fn command(&self, exe: impl AsRef<Path>) -> Command {
        let mut cmd = Command::new(exe.as_ref());
        let home = self.stage.join("home");
        cmd.env_clear()
            .current_dir(&self.stage)
            .env("PATH", format!("{}/bin:/usr/bin:/bin", self.java.display()))
            .env("LANG", "C.UTF-8")
            .env("JAVA_HOME", &self.java)
            .env(
                "JAVA_TOOL_OPTIONS",
                format!("-Duser.home={}", home.display()),
            )
            .env("HOME", home)
            .env("TMPDIR", self.stage.join("tmp"))
            .env("ANDROID_HOME", &self.sdk)
            .env("ANDROID_SDK_ROOT", &self.sdk)
            .env("ANDROID_AVD_HOME", self.stage.join("avd"))
            .env("ANDROID_USER_HOME", self.stage.join("android-user"))
            .env("ANDROID_EMULATOR_HOME", self.stage.join("android-user"))
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::null());
        cmd
    }

    fn tool(&self, exe: impl AsRef<Path>) -> Command {
        let mut cmd = self.command("/usr/bin/timeout");
        cmd.args(["--kill-after=5", "120"]).arg(exe.as_ref());
        cmd
    }

    fn evidence(&self, file: &str) -> PathBuf {
        self.stage.join("evidence").join(file)
    }

    fn record(&self, line: &str) -> Result<()> {
        eprintln!("{line}");
        writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.evidence("steps.txt"))?,
            "{line}"
        )?;
        Ok(())
    }

    fn verify(&self, sha: &str, path: &Path) -> Result<()> {
        check_digest(path, sha)?;
        let tools = self.sdk.join("build-tools/37.0.0");
        let certs = output(
            self.tool(tools.join("apksigner"))
                .args(["verify", "--verbose", "--print-certs"])
                .arg(path),
        )?;
        let badging = output(
            self.tool(tools.join("aapt2"))
                .args(["dump", "badging"])
                .arg(path),
        )?;
        check_identity(&badging, &certs)?;
        let manifest = output(
            self.tool(tools.join("aapt2"))
                .args(["dump", "xmltree", "--file", "AndroidManifest.xml"])
                .arg(path),
        )?;
        ensure!(
            manifest.lines().all(|line| {
                !(line.contains("android:testOnly(") || line.contains("android:debuggable("))
                    || line.ends_with("=false")
                    || line.ends_with("=(type 0x12)0x0")
            }) && !manifest.contains(IME_PACKAGE)
                && !manifest.contains("android.permission.BIND_INPUT_METHOD")
                && !manifest.contains("android.view.InputMethod"),
            "release manifest contains a debug, test or keyboard declaration"
        );
        self.record(&format!(
            "{PACKAGE} {VERSION} code={VERSION_CODE} sha256={sha} signer={SIGNER} arm64-v8a x86_64 offline"
        ))
    }

    fn adb(&self) -> Command {
        self.tool(self.sdk.join("platform-tools/adb"))
    }

    fn start(&self) -> Result<Phone<'_>> {
        for port in [5037, 5554, 5555] {
            TcpListener::bind(("127.0.0.1", port))
                .with_context(|| format!("refusing a busy runner port {port}"))?;
        }
        let avd = self.stage.join("avd").join(format!("{}.avd", self.name));
        let answer = self.stage.join("answer");
        fs::write(&answer, "no\n")?;
        output(
            self.tool(self.sdk.join("cmdline-tools/latest/bin/avdmanager"))
                .args([
                    "create",
                    "avd",
                    "--name",
                    &self.name,
                    "--package",
                    IMAGE,
                    "--device",
                    "pixel_6",
                    "--path",
                ])
                .arg(&avd)
                .stdin(fs::File::open(answer)?),
        )?;
        let config = avd.join("config.ini");
        let meta = config.symlink_metadata()?;
        ensure!(
            avd.canonicalize()? == avd && meta.is_file() && meta.nlink() == 1,
            "invalid new AVD"
        );
        fs::write(&config, display_config(&fs::read_to_string(&config)?))?;
        // Some SDK versions register AVDs under ANDROID_USER_HOME despite ANDROID_AVD_HOME.
        let ini = avd.with_extension("ini");
        if !ini.is_file() {
            fs::write(
                &ini,
                format!(
                    "avd.ini.encoding=UTF-8\npath={}\ntarget=android-35\n",
                    avd.display()
                ),
            )?;
        }
        ensure!(
            fs::read_to_string(ini)?
                .lines()
                .any(|s| s == format!("path={}", avd.display())),
            "wrong AVD registration"
        );
        output(self.adb().arg("start-server"))?;
        ensure!(
            devices(&output(self.adb().arg("devices"))?)?.is_empty(),
            "runner already has devices"
        );
        let log = fs::File::create_new(self.stage.join("emulator.log"))?;
        let emulator = self
            .command(self.sdk.join("emulator/emulator"))
            .args([
                "-avd",
                &self.name,
                "-port",
                "5554",
                "-no-snapshot",
                "-no-window",
                "-no-audio",
                "-no-boot-anim",
                "-gpu",
                "swiftshader",
                "-no-metrics",
                "-accel",
                "on",
                "-camera-back",
                "none",
                "-camera-front",
                "none",
                "-prop",
                &format!("qemu.mcbtodo={}", self.name),
            ])
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?;
        let mut phone = Phone {
            job: self,
            emulator,
            transport: String::new(),
            dumps: 0,
        };
        phone.attach()?;
        Ok(phone)
    }
}

fn bytes(cmd: &mut Command) -> Result<Vec<u8>> {
    let out = cmd.output().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(
        out.status.success(),
        "{cmd:?} exited with {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

fn output(cmd: &mut Command) -> Result<String> {
    Ok(String::from_utf8(bytes(cmd)?)?.trim().to_owned())
}

fn devices(list: &str) -> Result<Vec<&str>> {
    let mut lines = list.lines();
    ensure!(
        lines.next() == Some("List of devices attached"),
        "unexpected adb device report"
    );
    Ok(lines.filter(|line| !line.trim().is_empty()).collect())
}

fn transport(list: &str) -> Result<&str> {
    let rows = devices(list)?;
    let [row] = rows.as_slice() else {
        bail!("expected exactly one new emulator")
    };
    let mut fields = row.split_ascii_whitespace();
    ensure!(
        fields.next() == Some(SERIAL) && fields.next() == Some("device"),
        "unexpected adb device"
    );
    fields
        .find_map(|field| field.strip_prefix("transport_id:"))
        .filter(|id| decimal(id))
        .context("no adb transport ID")
}

fn retry<T>(seconds: u64, mut check: impl FnMut() -> Result<T>) -> Result<T> {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        match check() {
            Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(750)),
            result => return result,
        }
    }
}

struct Phone<'a> {
    job: &'a Job,
    emulator: Child,
    transport: String,
    dumps: usize,
}

impl Drop for Phone<'_> {
    fn drop(&mut self) {
        // Only terminate the emulator process we spawned. Never target a device by port for cleanup.
        let _ = self.emulator.kill();
        let _ = self.emulator.wait();
    }
}

fn check_phone(props: &str, name: &str) -> Result<()> {
    let has = |key: &str, value: &str| {
        let expected = format!("[{key}]: [{value}]");
        props.lines().any(|line| line == expected)
    };
    ensure!(
        has("ro.kernel.qemu", "1")
            && has("ro.product.cpu.abi", "x86_64")
            && has("ro.build.version.sdk", "35")
            && has("sys.boot_completed", "1"),
        "expected a booted x86_64 API 35 emulator"
    );
    ensure!(
        [
            "ro.boot.qemu.avd_name",
            "ro.kernel.qemu.avd_name",
            "qemu.avd_name",
            "qemu.mcbtodo"
        ]
        .iter()
        .any(|key| has(key, name)),
        "emulator belongs to another job"
    );
    Ok(())
}

impl Phone<'_> {
    fn attach(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            ensure!(
                self.emulator.try_wait()?.is_none(),
                "emulator exited during boot"
            );
            ensure!(
                Instant::now() < deadline,
                "timed out booting dedicated emulator"
            );
            let list = output(self.job.adb().args(["devices", "-l"]))?;
            let rows = devices(&list)?;
            ensure!(
                rows.len() < 2
                    && rows
                        .iter()
                        .all(|s| s.split_ascii_whitespace().next() == Some(SERIAL)),
                "unexpected device during boot"
            );
            if let Ok(id) = transport(&list) {
                self.transport = id.to_owned();
                if let Ok(props) = self.shell(&["getprop"])
                    && props.lines().any(|s| s == "[sys.boot_completed]: [1]")
                {
                    check_phone(&props, &self.job.name)?;
                    return self.job.record(&format!(
                        "{SERIAL} {} x86_64 API 35 booted, transport {id}",
                        self.job.name
                    ));
                }
            }
            thread::sleep(Duration::from_secs(2));
        }
    }

    // A disconnected transport cannot silently redirect a write to a new emulator on the same port.
    fn adb(&self) -> Command {
        let mut cmd = self.job.adb();
        cmd.args(["-t", &self.transport]);
        cmd
    }

    fn shell(&self, args: &[&str]) -> Result<String> {
        output(self.adb().arg("shell").args(args))
    }

    fn guard(&self) -> Result<()> {
        let list = output(self.job.adb().args(["devices", "-l"]))?;
        ensure!(transport(&list)? == self.transport, "adb transport changed");
        check_phone(&self.shell(&["getprop"])?, &self.job.name)
    }

    fn offline(&self) -> Result<()> {
        self.guard()?;
        ensure!(
            self.shell(&["settings", "get", "global", "airplane_mode_on"])? == "1",
            "airplane mode required"
        );
        Ok(())
    }

    fn configure(&mut self) -> Result<()> {
        self.guard()?;
        ensure!(
            self.shell(&["pm", "list", "packages", PACKAGE])?.is_empty(),
            "AVD already contains mcbtodo"
        );
        self.shell(&["svc", "power", "stayon", "true"])?;
        self.shell(&["input", "keyevent", "KEYCODE_MENU"])?;
        self.shell(&["wm", "size", "720x1348"])?;
        self.shell(&["wm", "density", "290"])?;
        self.shell(&["wm", "user-rotation", "lock", "0"])?;
        for key in [
            "window_animation_scale",
            "transition_animation_scale",
            "animator_duration_scale",
        ] {
            self.shell(&["settings", "put", "global", key, "0"])?;
        }
        self.shell(&[
            "settings",
            "put",
            "secure",
            "show_ime_with_hard_keyboard",
            "1",
        ])?;
        self.shell(&["cmd", "connectivity", "airplane-mode", "enable"])?;
        self.shell(&["svc", "wifi", "disable"])?;
        self.shell(&["svc", "data", "disable"])?;
        self.offline()?;
        self.await_home()?;
        self.job
            .record("Empty AVD, airplane mode, Wi-Fi and data disabled, 720x1348 density 290")
    }

    fn install(&self, sha: &str, path: &Path) -> Result<()> {
        self.offline()?;
        ensure!(
            self.shell(&["pm", "list", "packages", PACKAGE])?.is_empty(),
            "expected a clean installation"
        );
        check_digest(path, sha)?;
        let report = output(self.adb().args(["install", "--no-incremental"]).arg(path))?;
        ensure!(
            report.lines().any(|s| s == "Success"),
            "install failed: {report}"
        );
        let info = self.shell(&["dumpsys", "package", PACKAGE])?;
        for field in [
            format!("versionCode={VERSION_CODE}"),
            format!("versionName={VERSION}"),
        ] {
            ensure!(
                info.split_ascii_whitespace().any(|s| s == field),
                "installed APK missing {field}"
            );
        }
        self.job.record(&format!(
            "Installed {PACKAGE} {VERSION} (code {VERSION_CODE})"
        ))
    }

    fn cold_launch(&self) -> Result<()> {
        self.offline()?;
        self.shell(&["am", "force-stop", PACKAGE])?;
        let log = self.shell(&["am", "start", "-W", "-n", &format!("{PACKAGE}/{GPUI}")])?;
        ensure!(
            log.lines().any(|s| s == "Status: ok") && log.lines().any(|s| s == "LaunchState: COLD"),
            "expected cold launch: {log}"
        );
        self.job.record(&log)
    }

    fn foreground(&self) -> Result<()> {
        let log = self.shell(&["dumpsys", "activity", "activities"])?;
        ensure!(
            resumed(&log)?.0 == format!("{PACKAGE}/{GPUI}"),
            "GPUI is not resumed"
        );
        Ok(())
    }

    fn instance(&self) -> Result<Instance> {
        let log = self.shell(&["dumpsys", "activity", "activities"])?;
        let (component, task) = resumed(&log)?;
        ensure!(
            component == format!("{PACKAGE}/{GPUI}"),
            "GPUI is not in front"
        );
        Ok(Instance {
            pid: self.shell(&["pidof", PACKAGE])?.parse()?,
            task,
        })
    }

    fn resume(&self, original: Instance) -> Result<()> {
        let launcher = self.launcher()?;
        self.shell(&["input", "keyevent", "KEYCODE_HOME"])?;
        retry(20, || {
            let log = self.shell(&["dumpsys", "activity", "activities"])?;
            let (component, task) = resumed(&log)?;
            ensure!(
                component.starts_with(&format!("{launcher}/")) && task != original.task,
                "Home did not take focus"
            );
            Ok(())
        })?;
        ensure!(
            self.shell(&["pidof", PACKAGE])?.parse::<u32>()? == original.pid,
            "background process exited"
        );
        self.job.record(&format!(
            "Home {launcher} in front, GPUI {original:?} backgrounded"
        ))?;

        // Exercise the same public activity used by the launcher, including its launch flags.
        let log = self.shell(&[
            "am",
            "start",
            "-W",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.LAUNCHER",
            "-f",
            "0x10200000",
            "-n",
            &format!("{PACKAGE}/{GPUI}"),
        ])?;
        ensure!(
            log.lines().any(|s| s == "Status: ok") && !log.contains("LaunchState: COLD"),
            "expected a live resume: {log}"
        );
        let current = retry(30, || self.instance())?;
        original.require(current)?;
        self.job
            .record(&format!("{log}\nResumed original {current:?}"))
    }

    fn lifecycle(&self) -> Result<()> {
        self.offline()?;
        let original = self.instance()?;
        self.resume(original)?;
        // Check the retained list before any taps could navigate back to it.
        for (name, display, rotation) in [
            ("resumed", Display::Portrait, None),
            ("landscape", Display::Landscape, Some("1")),
            ("portrait", Display::Portrait, Some("0")),
        ] {
            if let Some(rotation) = rotation {
                self.offline()?;
                self.shell(&["wm", "user-rotation", "lock", rotation])?;
            }
            self.read_frame(name, display, |tsv| check_list(tsv, true, display))?;
            original.require(self.instance()?)?;
            self.job.record(&format!(
                "{name}.png verified {display:?}, {original:?}, retained work list"
            ))?;
        }
        retry(20, || self.button(Button::Add))?;
        self.offline()
    }

    fn tap(&self, (x, y): (usize, usize)) -> Result<()> {
        ensure!(x < WIDTH && y < HEIGHT, "tap outside display");
        self.shell(&["input", "tap", &x.to_string(), &y.to_string()])?;
        Ok(())
    }

    fn hierarchy(&mut self) -> Result<String> {
        // A failed accessibility dump must never reuse coordinates from an earlier screen.
        self.dumps += 1;
        let xml = format!("/data/local/tmp/mcbtodo-{}.xml", self.dumps);
        self.shell(&["uiautomator", "dump", &xml])?;
        output(self.adb().args(["exec-out", "cat", &xml]))
    }

    fn screenshot(&self, name: &str) -> Result<PathBuf> {
        self.capture(name, Display::Portrait)
    }

    fn capture(&self, name: &str, display: Display) -> Result<PathBuf> {
        self.foreground()?;
        let png = bytes(self.adb().args(["exec-out", "screencap", "-p"]))?;
        display.check_png(&png)?;
        let path = self.job.evidence(&format!("{name}.png"));
        fs::write(&path, png)?;
        Ok(path)
    }

    fn start_workspace(&mut self, import: bool) -> Result<()> {
        self.cold_launch()?;
        let button = retry(45, || {
            self.foreground()?;
            welcome(&self.hierarchy()?, import)
        })?;
        self.offline()?;
        self.foreground()?;
        self.tap(button)
    }

    fn pick_document(&mut self, save: bool) -> Result<()> {
        let (activity, point) = retry(45, || {
            let log = self.shell(&["dumpsys", "activity", "activities"])?;
            let (activity, _) = resumed(&log)?;
            let (package, _) = activity.split_once('/').context("no foreground package")?;
            let point = document_picker(&self.hierarchy()?, package, save)?;
            Ok((activity.to_owned(), point))
        })?;
        self.offline()?;
        let log = self.shell(&["dumpsys", "activity", "activities"])?;
        ensure!(resumed(&log)?.0 == activity, "SAF picker changed");
        self.tap(point)?;
        let action = if save {
            "saved in Downloads"
        } else {
            "selected for import"
        };
        self.job.record(&format!("SAF {action}: {ARCHIVE_NAME}"))
    }

    fn archive_digest(&self, expected: &str) -> Result<()> {
        verified_download(&self.shell(&["sha256sum", ARCHIVE_PATH])?, expected)
    }

    fn export_backup(&mut self) -> Result<String> {
        self.offline()?;
        self.foreground()?;
        self.shell(&["test", "!", "-e", ARCHIVE_PATH])?;
        let (_, toolbar) = self.button(Button::Add)?;
        let menu = workbench_button(&self.hierarchy()?, "更多视图与命令")?;
        self.tap(menu)?;
        self.tap(self.read_screen("backup-menu", |tsv| backup_menu(tsv, toolbar))?)?;
        let point = retry(25, || {
            self.foreground()?;
            let (point, message) = dialog(
                &self.hierarchy()?,
                "备份本机工作区",
                "android:id/button1",
                "选择保存位置",
            )?;
            ensure!(
                message.contains("文件未加密") && message.contains("保存后将回读并核对摘要"),
                "missing backup safety notice"
            );
            Ok(point)
        })?;
        self.tap(point)?;
        self.pick_document(true)?;
        let (done, sha) = retry(60, || {
            self.foreground()?;
            backup_confirmation(&self.hierarchy()?)
        })?;
        self.archive_digest(&sha)?;
        self.job.record(&format!(
            "GPUI read-back and Downloads SHA-256 match for two items: {sha}"
        ))?;
        self.foreground()?;
        self.tap(done)?;
        self.wait_for_workbench()?;
        Ok(sha)
    }

    fn restore_backup(&mut self, apk_sha: &str, candidate: &Path) -> Result<()> {
        let sha = self.export_backup()?;
        // The completion dialog shows a digest, not a workspace ID. Read only the
        // metadata member to stdout. No extraction on disk or private app access.
        self.offline()?;
        self.archive_digest(&sha)?;
        let source = backup_source(&self.shell(&[
            "toybox",
            "tar",
            "-xOf",
            ARCHIVE_PATH,
            "android-handoff.json",
        ])?)?;

        // This is the only uninstall in the driver. Re-check the running child, its
        // transport and marker, the staged production APK and the readable archive first.
        self.job.verify(apk_sha, candidate)?;
        ensure!(
            self.emulator.try_wait()?.is_none(),
            "the dedicated emulator exited"
        );
        self.offline()?;
        self.foreground()?;
        self.archive_digest(&sha)?;
        ensure!(
            output(self.adb().args(["uninstall", PACKAGE]))? == "Success",
            "clean removal failed on disposable AVD"
        );
        ensure!(
            self.shell(&["pm", "list", "packages", PACKAGE])?.is_empty(),
            "app still installed"
        );
        self.archive_digest(&sha)?;
        self.job
            .record("Removed only the disposable installation, backup intact")?;
        self.install(apk_sha, candidate)?;
        self.start_workspace(true)?;
        self.archive_digest(&sha)?;
        self.pick_document(false)?;
        // The protected review is never photographed or copied into the evidence.
        let (button, epoch) = retry(45, || {
            self.foreground()?;
            review(&self.hierarchy()?, &source, &sha)
        })?;
        self.offline()?;
        self.foreground()?;
        self.archive_digest(&sha)?;
        self.job.record(&format!(
            "GPUI backup workspace {} revision {}, epoch {} → {epoch}, 2 items, 0 prior records, SHA-256 {sha}",
            source.root, source.seq, source.epoch
        ))?;
        self.tap(button)?;
        self.work_list("restored", true)?;
        self.cold_launch()?;
        self.work_list("restored-cold", true)?;
        self.archive_digest(&sha)?;
        self.job.record(
            "PASS: same build and workspace, fresh generation, two restored rows after cold start",
        )
    }

    fn ime_probe(&mut self, fixture: &Fixture) -> Result<()> {
        self.offline()?;
        self.foreground()?;
        ensure!(
            private(&fixture.apk)?.is_file()
                && crate::engineering::digest(&fixture.apk)? == fixture.sha,
            "staged test keyboard changed"
        );
        ensure!(
            self.shell(&["pm", "list", "packages", IME_PACKAGE])?
                .is_empty(),
            "the test input service is already installed"
        );
        let previous = self.shell(&["settings", "get", "secure", "default_input_method"])?;
        ensure!(safe_ime(&previous), "unexpected previous input method");
        let report = output(
            self.adb()
                .args(["install", "-t", "--no-incremental"])
                .arg(&fixture.apk),
        )?;
        ensure!(
            report.lines().any(|line| line == "Success"),
            "installing test keyboard failed"
        );
        let outcome = self
            .shell(&["ime", "enable", IME])
            .and_then(|_| self.type_chinese());
        // Always restore the prior system keyboard before testing persistence, including
        // on a failed assertion. Never attempt cleanup after a transport change.
        self.guard()?;
        let reset = self.shell(&["ime", "set", &previous]);
        let disable = self.shell(&["ime", "disable", IME]);
        reset?;
        disable?;
        ensure!(
            self.shell(&["settings", "get", "secure", "default_input_method"])? == previous
                && !self
                    .shell(&["ime", "list", "-s"])?
                    .lines()
                    .any(|service| service
                        .split_once('/')
                        .is_some_and(|(package, _)| package == IME_PACKAGE)),
            "failed to restore the default keyboard or disable the test input method"
        );
        self.job
            .record("Restored the default keyboard and disabled the temporary IME")?;
        outcome?;
        self.cold_launch()?;
        self.work_list("ime-cold-all", true)?;
        self.check_chinese("ime-cold", TextStage::List)?;
        self.job.record("PASS: composed, committed and retained 安卓排程验证 with a visible emoji after cold start")
    }

    fn type_chinese(&mut self) -> Result<()> {
        self.shell(&["ime", "set", IME])?;
        retry(15, || {
            let current = self.shell(&["settings", "get", "secure", "default_input_method"])?;
            ensure!(
                current == IME || current == format!("{IME_PACKAGE}/{IME_PACKAGE}.TestIme"),
                "test IME is not active"
            );
            Ok(())
        })?;
        self.tap(self.button(Button::Add)?)?;
        let keys = retry(30, || keyboard_keys(&self.raw_frame()?))?;
        self.screenshot("ime-ready")?;
        self.tap(keys[2])?; // 预编辑+
        self.check_chinese("ime-composing", TextStage::Composing)?;
        let keys = retry(20, || keyboard_keys(&self.raw_frame()?))?;
        self.tap(keys[3])?; // 确认+
        self.check_chinese("ime-committed", TextStage::Committed)?;
        self.submit_and_check_list("ime-created-all", true)?;
        self.check_chinese("ime-created", TextStage::List)
    }

    fn check_chinese(&self, name: &str, stage: TextStage) -> Result<()> {
        self.read_frame_in(name, Display::Portrait, "chi_sim", |tsv| {
            chinese_title(&self.raw_frame()?, tsv, stage)
        })
    }

    fn raw_frame(&self) -> Result<Vec<u8>> {
        self.foreground()?;
        bytes(self.adb().args(["exec-out", "screencap"]))
    }

    fn button(&self, kind: Button) -> Result<Point> {
        locate_button(&self.raw_frame()?, kind)
    }

    fn read_screen<T>(&self, name: &str, check: impl Fn(&str) -> Result<T>) -> Result<T> {
        self.read_frame(name, Display::Portrait, check)
    }

    fn read_frame<T>(
        &self,
        name: &str,
        display: Display,
        check: impl Fn(&str) -> Result<T>,
    ) -> Result<T> {
        self.read_frame_in(name, display, "eng", check)
    }

    fn read_frame_in<T>(
        &self,
        name: &str,
        display: Display,
        language: &str,
        check: impl Fn(&str) -> Result<T>,
    ) -> Result<T> {
        retry(30, || {
            let path = self.capture(name, display)?;
            // Try sparse text first, then a uniform block for tightly packed list rows.
            for mode in ["11", "6"] {
                let tsv = output(
                    self.job
                        .tool("/usr/bin/tesseract")
                        .arg(&path)
                        .args(["stdout", "--psm", mode, "-l", language, "tsv"]),
                )?;
                let result = check(&tsv);
                if result.is_ok() || mode == "6" {
                    fs::write(self.job.evidence(&format!("{name}.tsv")), &tsv)?;
                    return result;
                }
            }
            unreachable!()
        })
        .with_context(|| format!("reading {name}"))
    }

    fn wait_for_workbench(&mut self) -> Result<()> {
        // Setup, backup and the canvas share a single Activity. A foreground
        // match alone must never authorize a screenshot of a protected dialog.
        retry(25, || {
            self.foreground()?;
            workbench_visible(&self.hierarchy()?)
        })
    }

    fn select_work_list(&mut self) -> Result<()> {
        self.offline()?;
        self.wait_for_workbench()?;
        let tab = retry(55, || {
            self.foreground()?;
            workbench_button(&self.hierarchy()?, "工作项")
        })?;
        self.tap(tab)
    }

    fn work_list(&mut self, name: &str, both: bool) -> Result<()> {
        self.select_work_list()?;
        self.read_screen(name, |tsv| check_list(tsv, both, Display::Portrait))?;
        let titles = if both {
            format!("{FIRST_ITEM} and {SECOND_ITEM} in distinct rows")
        } else {
            FIRST_ITEM.to_owned()
        };
        self.job.record(&format!("{name}.png verified {titles}"))
    }

    fn submit_and_check_list(&mut self, name: &str, both: bool) -> Result<()> {
        self.tap(retry(20, || self.button(Button::Create))?)?;
        // The form can still show the entered title after tapping Create.
        // Wait for it to close, then verify the actual rows before cold launch.
        retry(25, || create_sheet_closed(&self.raw_frame()?))?;
        self.work_list(name, both)
    }

    fn add_offline(&mut self, label: &str, title: &str, point: Point) -> Result<()> {
        self.offline()?;
        self.foreground()?;
        self.tap(point)?;
        retry(25, || self.button(Button::Create)).inspect_err(|_| {
            let _ = self.screenshot("missing-form");
        })?;
        self.screenshot(&format!("{label}-form"))?;
        // The form focuses the title automatically. Wait for the IME and re-locate the
        // button after text entry because adjustResize moves the sheet above the IME.
        thread::sleep(Duration::from_secs(1));
        self.foreground()?;
        self.shell(&["input", "text", title])?;
        self.read_screen(&format!("{label}-filled"), |tsv| {
            ensure!(
                title_rows(tsv, title, 50..145, 210..730).len() == 1,
                "new title missing from form"
            );
            Ok(())
        })?;
        self.submit_and_check_list(&format!("{label}-created"), title == SECOND_ITEM)
    }
}

pub(crate) fn run(args: Args) -> Result<()> {
    let job = Job::create(&args)?;
    let candidate = job.stage.join("candidate.apk");
    job.record(&format!("Repository {REPO}, asset {}", args.asset_id))?;
    job.verify(&args.sha256, &candidate)?;
    let fixture = job.prepare_ime()?;
    let mut phone = job.start()?;
    phone.configure()?;
    phone.install(&args.sha256, &candidate)?;
    phone.start_workspace(false)?;
    // An empty week shows the first-work prompt instead of the toolbar add button.
    let first = retry(60, || {
        phone.foreground()?;
        workbench_button(&phone.hierarchy()?, "新建第一项工作")
    })?;
    phone.add_offline("first", FIRST_ITEM, first)?;
    phone.cold_launch()?;
    phone.work_list("first-list", false)?;
    phone.add_offline("second", SECOND_ITEM, phone.button(Button::Add)?)?;
    phone.cold_launch()?;
    phone.work_list("cold-1", true)?;
    phone.lifecycle()?;
    phone.cold_launch()?;
    phone.work_list("cold-2", true)?;
    job.record("PASS: both offline items present after two cold launches")?;
    phone.restore_backup(&args.sha256, &candidate)?;
    phone.ime_probe(&fixture)?;
    phone.offline()
}

// uiautomator emits one double-quoted attribute per key and escapes XML punctuation.
fn attr<'a>(item: &'a str, key: &str) -> Option<&'a str> {
    item.split_once(&format!(" {key}=\""))?
        .1
        .split_once('"')
        .map(|p| p.0)
}

fn nodes(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("<node ")
        .skip(1)
        .filter_map(|s| s.split_once('>').map(|p| p.0))
}

fn workbench_visible(xml: &str) -> Result<()> {
    let mut surface = false;
    for item in nodes(xml) {
        if matches!(
            attr(item, "resource-id"),
            Some(
                "android:id/alertTitle"
                    | "android:id/message"
                    | "android:id/button1"
                    | "android:id/button2"
                    | "android:id/button3"
            )
        ) {
            bail!("protected system dialog still visible");
        }
        surface |= attr(item, "package") == Some(PACKAGE)
            && attr(item, "enabled") == Some("true")
            && matches!(
                attr(item, "class"),
                Some(
                    "android.widget.FrameLayout"
                        | "android.view.View"
                        | "android.view.SurfaceView"
                        | "android.view.ViewGroup"
                )
            );
    }
    ensure!(surface, "waiting for the production workbench");
    Ok(())
}

fn matching<'a>(
    xml: &'a str,
    id: &str,
    class: &str,
    package: &str,
    text: Option<&str>,
) -> Result<&'a str> {
    let mut matched = nodes(xml).filter(|item| {
        attr(item, "resource-id") == Some(id)
            && attr(item, "class") == Some(class)
            && text.is_none_or(|expected| attr(item, "text") == Some(expected))
    });
    let item = matched.next().with_context(|| format!("missing {id}"))?;
    ensure!(
        matched.next().is_none()
            && attr(item, "package") == Some(package)
            && attr(item, "enabled") == Some("true"),
        "unexpected node {id}"
    );
    Ok(item)
}

fn workbench_button(xml: &str, label: &str) -> Result<Point> {
    workbench_visible(xml)?;
    let mut buttons = nodes(xml).filter(|n| attr(n, "content-desc") == Some(label));
    let button = buttons
        .next()
        .with_context(|| format!("missing workbench button {label}"))?;
    ensure!(
        buttons.next().is_none()
            && attr(button, "class") == Some("android.widget.Button")
            && attr(button, "package") == Some(PACKAGE)
            && attr(button, "enabled") == Some("true"),
        "unexpected workbench button {label}"
    );
    clickable(button)
}

fn clickable(item: &str) -> Result<Point> {
    ensure!(
        attr(item, "clickable") == Some("true"),
        "node is not clickable"
    );
    Ok(bounds(item)?.center())
}

struct Rect {
    start: Point,
    end: Point,
}

impl Rect {
    fn center(&self) -> Point {
        (
            (self.start.0 + self.end.0) / 2,
            (self.start.1 + self.end.1) / 2,
        )
    }
    fn contains(&self, (x, y): Point) -> bool {
        (self.start.0..self.end.0).contains(&x) && (self.start.1..self.end.1).contains(&y)
    }
}

fn bounds(item: &str) -> Result<Rect> {
    let (start, end) = attr(item, "bounds")
        .and_then(|s| s.strip_prefix('[')?.strip_suffix(']')?.split_once("]["))
        .context("invalid node bounds")?;
    let point = |s: &str| -> Result<(usize, usize)> {
        let (x, y) = s.split_once(',').context("invalid point")?;
        Ok((x.parse()?, y.parse()?))
    };
    let ((x1, y1), (x2, y2)) = (point(start)?, point(end)?);
    ensure!(
        x1 < x2 && y1 < y2 && x2 <= WIDTH && y2 <= HEIGHT,
        "inaccessible control"
    );
    Ok(Rect {
        start: (x1, y1),
        end: (x2, y2),
    })
}

fn uuid(value: &str) -> bool {
    value != "00000000-0000-0000-0000-000000000000"
        && value.len() == 36
        && value.bytes().enumerate().all(|(i, ch)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                ch == b'-'
            } else {
                ch.is_ascii_hexdigit()
            }
        })
}

type Point = (usize, usize);

#[derive(serde::Deserialize)]
struct Workspace {
    root: String,
    epoch: String,
    seq: u64,
    digest: String,
}

fn backup_source(json: &str) -> Result<Workspace> {
    let envelope: serde_json::Value = serde_json::from_str(json)?;
    let snapshot = &envelope["snapshot"];
    let source = &envelope["source"];
    let workspace: Workspace = serde_json::from_value(snapshot.clone())?;
    ensure!(
        envelope["version"] == 1
            && envelope["sha256"].as_str().is_some_and(is_digest)
            && is_digest(&workspace.digest)
            && source["package"] == "gpui"
            && source["cursor"] == *snapshot
            && source.get("selection") == Some(&serde_json::Value::Null)
            && source["decisions"]
                == serde_json::json!({"pending":null,"retired":null,"acknowledged":null})
            && source.get("history").is_none()
            && uuid(&workspace.root)
            && uuid(&workspace.epoch)
            && workspace.seq >= 2,
        "expected a fresh GPUI snapshot with no prior records"
    );
    Ok(workspace)
}

fn welcome(xml: &str, import: bool) -> Result<Point> {
    let (id, caption) = if import {
        ("android:id/button2", "导入工作区")
    } else {
        ("android:id/button1", "新建本地工作区")
    };
    let (button, text) = dialog(xml, "开始使用 mcbtodo", id, caption)?;
    ensure!(
        text.contains("本机尚未建立工作区")
            && text.contains("正式版备份")
            && text.contains("不能被导入覆盖"),
        "expected a clean install with formal backup import"
    );
    Ok(button)
}

fn dialog(xml: &str, title: &str, button_id: &str, caption: &str) -> Result<(Point, String)> {
    let heading = matching(
        xml,
        "android:id/alertTitle",
        "android.widget.TextView",
        PACKAGE,
        None,
    )?;
    let message = matching(
        xml,
        "android:id/message",
        "android.widget.TextView",
        PACKAGE,
        None,
    )?;
    let accept = matching(xml, button_id, "android.widget.Button", PACKAGE, None)?;
    ensure!(
        attr(heading, "text") == Some(title) && attr(accept, "text") == Some(caption),
        "expected {title} with {caption}"
    );
    let text = attr(message, "text")
        .context("missing dialog message")?
        .replace("&#10;", "\n");
    Ok((clickable(accept)?, text))
}

fn review(xml: &str, source: &Workspace, sha: &str) -> Result<(Point, String)> {
    let (button, summary) = dialog(xml, "核对导入副本", "android:id/button1", "确认使用副本")?;
    let lines: Vec<_> = summary.lines().filter(|s| !s.is_empty()).collect();
    let [
        "正式版备份",
        root,
        from,
        to,
        "共 2 项工作。",
        "已保留 0 条以往迁移核对记录，仅供追溯，不会重发请求。恢复会更换世代。",
        "请与导出时的 SHA-256 核对",
        digest,
        "请核对以上内容。确认后启用副本，原库保留。",
    ] = lines.as_slice()
    else {
        bail!("expected a clean two-item GPUI backup review with no prior records");
    };
    let epoch = to
        .strip_prefix("新世代 ")
        .context("missing new generation")?;
    ensure!(
        *root == format!("工作区 {}", source.root)
            && *from == format!("原世代 {} · 版本 {}", source.epoch, source.seq)
            && uuid(epoch)
            && !epoch.eq_ignore_ascii_case(&source.epoch)
            && *digest == sha,
        "unexpected workspace, generation or backup digest"
    );
    Ok((button, epoch.to_owned()))
}

fn backup_confirmation(xml: &str) -> Result<(Point, String)> {
    let (point, summary) = dialog(xml, "已回读并核对备份", "android:id/button1", "完成")?;
    let sha = summary.strip_prefix("共 2 项工作。请另行保存摘要。全新安装时先选择「导入工作区」，核对摘要后再恢复。\n\nSHA-256\n").context("expected a verified two-item backup")?;
    ensure!(is_digest(sha), "invalid backup SHA-256");
    Ok((point, sha.to_owned()))
}

fn backup_menu(tsv: &str, toolbar: usize) -> Result<Point> {
    // Keep the same search area relative to the measured workbench toolbar.
    // The Android-only workspace notice sits just above the backup action.
    let rows = title_rows(
        tsv,
        "Android",
        300..390,
        toolbar.saturating_sub(14)..toolbar + 86,
    );
    let [top] = rows.as_slice() else {
        bail!("backup menu anchor missing or ambiguous")
    };
    Ok((431, top + 60))
}

fn document_picker(xml: &str, package: &str, save: bool) -> Result<Point> {
    ensure!(
        matches!(
            package,
            "com.android.documentsui" | "com.google.android.documentsui"
        ),
        "unexpected document picker"
    );
    if save {
        let name = matching(
            xml,
            "android:id/title",
            "android.widget.EditText",
            package,
            None,
        )?;
        let save = matching(
            xml,
            "android:id/button1",
            "android.widget.Button",
            package,
            None,
        )?;
        ensure!(
            attr(name, "text") == Some(ARCHIVE_NAME)
                && attr(save, "text")
                    .is_some_and(|s| s.eq_ignore_ascii_case("save") || s == "保存"),
            "unexpected SAF filename or save button"
        );
        ensure!(
            nodes(xml).any(|item| attr(item, "package") == Some(package)
                && attr(item, "resource-id").is_some_and(
                    |s| s.ends_with(":id/breadcrumb_text") || s.ends_with(":id/header_title")
                )
                && matches!(
                    attr(item, "text"),
                    Some("Downloads" | "Files in Downloads" | "下载" | "下载内容")
                )),
            "a local Downloads destination is required"
        );
        return clickable(save);
    }
    // The file title itself is a TextView. Tap it inside the containing enabled
    // card, avoiding the adjacent file icon and any similarly named documents.
    let file = matching(
        xml,
        "android:id/title",
        "android.widget.TextView",
        package,
        Some(ARCHIVE_NAME),
    )?;
    let point = bounds(file)?.center();
    let mut cards = nodes(xml).filter(|item| {
        attr(item, "package") == Some(package)
            && attr(item, "resource-id").is_some_and(|s| s.ends_with(":id/item_root"))
            && attr(item, "clickable") == Some("true")
            && attr(item, "enabled") == Some("true")
            && bounds(item).is_ok_and(|rect| rect.contains(point))
    });
    ensure!(
        cards.next().is_some() && cards.next().is_none(),
        "expected a unique enabled document row for the selected archive"
    );
    Ok(point)
}

fn verified_download(report: &str, sha: &str) -> Result<()> {
    ensure!(
        is_digest(sha) && report.split_whitespace().eq([sha, ARCHIVE_PATH]),
        "the local Downloads file must match the app's read-back digest"
    );
    Ok(())
}

#[derive(Clone, Copy)]
enum Button {
    Add,
    Create,
}

fn portrait_pixels(raw: &[u8]) -> Result<&[u8]> {
    const SIZE: usize = WIDTH * HEIGHT * 4;
    let header = raw
        .len()
        .checked_sub(SIZE)
        .context("short RGBA screenshot")?;
    ensure!(matches!(header, 12 | 16), "unsupported screencap header");
    let field = |offset| u32::from_le_bytes(raw[offset..offset + 4].try_into().unwrap());
    ensure!(
        field(0) == WIDTH as u32 && field(4) == HEIGHT as u32 && matches!(field(8), 1 | 2),
        "unexpected screencap format"
    );
    Ok(&raw[header..])
}

// Measure a complete button on the rendered surface. The API 35 Pixel 6 profile
// puts the same 62 px add button at y=217..279, versus 133..195 on API 37.
// Stop before the calendar's highlighted day and reject ambiguous bands.
fn locate_button(raw: &[u8], kind: Button) -> Result<Point> {
    measured_button(raw, kind)?.context("GPUI button not visible")
}

fn create_sheet_closed(raw: &[u8]) -> Result<()> {
    ensure!(
        measured_button(raw, Button::Create)?.is_none(),
        "create sheet is still visible"
    );
    Ok(())
}

fn measured_button(raw: &[u8], kind: Button) -> Result<Option<Point>> {
    let raw = portrait_pixels(raw)?;
    let (xs, ys, minimum) = match kind {
        Button::Add => (620..690, 90..300, 30),
        Button::Create => (513..656, 380..920, 65),
    };
    let mut band = None;
    let mut start = None;
    for y in ys.clone().chain([ys.end]) {
        let blue = y < ys.end
            && xs
                .clone()
                .filter(|x| {
                    let i = (y * WIDTH + x) * 4;
                    let (r, g, b) = (raw[i], raw[i + 1], raw[i + 2]);
                    r < 150 && b > 140 && b.saturating_sub(r.max(g)) > 65
                })
                .count()
                >= minimum;
        if blue {
            start.get_or_insert(y);
        } else if let Some(top) = start.take()
            && top > ys.start
            && y < ys.end
            && (44..=78).contains(&(y - top))
        {
            ensure!(band.is_none(), "ambiguous button position");
            band = Some((top + y) / 2);
        }
    }
    Ok(band.map(|y| ((xs.start + xs.end) / 2, y)))
}

fn safe_ime(previous: &str) -> bool {
    previous.split_once('/').is_some_and(|(package, service)| {
        !package.is_empty()
            && !service.is_empty()
            && package != IME_PACKAGE
            && [package, service].iter().all(|part| {
                part.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._".contains(&b))
            })
    })
}

#[derive(Clone, Copy)]
enum TextStage {
    Composing,
    Committed,
    List,
}

// OCR may transcribe 🙂 as a character. Verify the visible glyph separately from
// the fixed Chinese string. Exclude the keyboard's own caption from title searches.
fn yellow_glyph(
    rgba: &[u8],
    xs: std::ops::Range<usize>,
    ys: std::ops::Range<usize>,
) -> Result<Point> {
    let (mut left, mut right, mut top, mut bottom, mut count) = (WIDTH, 0, HEIGHT, 0, 0);
    for y in ys {
        for x in xs.clone() {
            let i = (y * WIDTH + x) * 4;
            if rgba[i] > 195 && rgba[i + 1] > 135 && rgba[i + 2] < 120 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
                count += 1;
            }
        }
    }
    ensure!(
        (160..=1400).contains(&count)
            && (14..=44).contains(&(right - left))
            && (14..=44).contains(&(bottom - top)),
        "expected a single yellow emoji in the title region"
    );
    Ok(((left + right) / 2, (top + bottom) / 2))
}

// Android draws the keyboard below the GPUI surface. Infer all four button
// centers from flat strips above and below the labels, independent of the
// system Button tint. Each strip must span four separate, equally spaced keys.
fn key_strip(row: &[u8]) -> Option<([u8; 4], [usize; 4])> {
    let mut centers = [0; 4];
    let mut tint = [0; 4];
    let (mut start, mut count) = (0, 0);
    for run in row.as_chunks::<4>().0.chunk_by(|a, b| a == b) {
        if (130..=176).contains(&run.len()) {
            let center = start + run.len() / 2;
            if count >= 4
                || (count != 0 && tint != run[0])
                || center.abs_diff((2 * count + 1) * WIDTH / 8) > 22
            {
                return None;
            }
            centers[count] = center;
            tint = run[0];
            count += 1;
        }
        start += run.len();
    }
    (count == 4).then_some((tint, centers))
}

fn keyboard_keys(raw: &[u8]) -> Result<[Point; 4]> {
    let rgba = portrait_pixels(raw)?;
    let (_, caption) = yellow_glyph(rgba, 530..665, 900..1240)?;
    // At 290 dpi the three-button system bar occupies the bottom 48 dp.
    // A clipped row or an emoji caption alone must not authorize a tap.
    let dp = |n: usize| (n * 290 + 80) / 160;
    let nav = HEIGHT - dp(48);
    let mut colors = std::collections::BTreeMap::new();
    for y in caption + dp(15)..nav {
        let row = &rgba[y * WIDTH * 4..(y + 1) * WIDTH * 4];
        if let Some((color, centers)) = key_strip(row) {
            colors
                .entry(color)
                .or_insert_with(Vec::new)
                .push((y, centers));
        }
    }
    let (tint, rows) = colors
        .into_iter()
        .max_by_key(|(_, rows)| rows.len())
        .context("missing four-key input panel")?;
    let &(bottom, centers) = rows.last().context("empty input panel")?;
    // The four title keys always occupy the bottom row. The test panel can
    // also have one diagnostic row between its caption and the title keys.
    let last = &rows[rows.partition_point(|(y, _)| bottom - y >= dp(58))..];
    let top = last[0].0;
    let middle = (top + bottom).div_ceil(2);
    ensure!(
        last.len() >= 32
            && (dp(39)..=dp(57)).contains(&(bottom - top))
            && bottom + dp(5) < nav
            && (dp(15)..=dp(30)).contains(&(rows[0].0 - caption))
            && last
                .iter()
                .all(|(_, xs)| xs.iter().zip(centers).all(|(x, mid)| x.abs_diff(mid) <= 4)),
        "test keyboard is obscured or keys moved"
    );
    for x in centers {
        let pixels = (middle - 12..=middle + 12).flat_map(|y| {
            rgba[(y * WIDTH + x - 52) * 4..(y * WIDTH + x + 52) * 4]
                .as_chunks::<4>()
                .0
        });
        ensure!(
            pixels
                .filter(|p| p[..3].iter().zip(tint).all(|(a, b)| a.abs_diff(b) > 55))
                .count()
                >= 80,
            "missing input key label"
        );
    }
    Ok(centers.map(|x| (x, middle)))
}

fn chinese_title(raw: &[u8], tsv: &str, stage: TextStage) -> Result<()> {
    let rgba = portrait_pixels(raw)?;
    let (start, xs, ys) = match stage {
        TextStage::Composing | TextStage::Committed => (70, 220..290, 350..760),
        TextStage::List => {
            create_sheet_closed(raw)?;
            // The new title can occupy any of three 76 px rows, even before restart.
            // Anchor the full search area to the measured toolbar (API 35/37).
            let (_, toolbar) = locate_button(raw, Button::Add)?;
            (135, 270..310, toolbar + 40..toolbar + 40 + 3 * 76)
        }
    };
    let (emoji_x, line) = yellow_glyph(rgba, xs, ys)?;
    let mut text = String::new();
    for (x, y, word) in words(tsv) {
        if (start..emoji_x - 12).contains(&x) && y.abs_diff(line) < 30 {
            text.extend(
                word.chars()
                    .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)),
            );
        }
    }
    ensure!(
        text.starts_with("安卓排程验证") && text.chars().count() <= 7,
        "expected one Chinese title next to the emoji"
    );
    if matches!(stage, TextStage::Composing | TextStage::Committed) {
        let underline = (line + 8..line + 25).any(|y| {
            (86..262)
                .filter(|x| {
                    let i = (y * WIDTH + x) * 4;
                    rgba[i..i + 3].iter().all(|value| *value < 130)
                })
                .count()
                >= 150
        });
        ensure!(
            underline == matches!(stage, TextStage::Composing),
            "unexpected Chinese composition underline"
        );
    }
    Ok(())
}

fn words(tsv: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    tsv.lines().filter_map(|line| {
        let mut fields = line.splitn(12, '\t');
        if fields.next()? != "5" {
            return None;
        }
        let x = fields.nth(5)?.parse().ok()?;
        let y = fields.next()?.parse().ok()?;
        Some((x, y, fields.nth(3)?))
    })
}

fn title_rows(
    tsv: &str,
    title: &str,
    xs: std::ops::Range<usize>,
    ys: std::ops::Range<usize>,
) -> Vec<usize> {
    let normalize = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let expected = normalize(title);
    words(tsv)
        .filter_map(|(x, y, word)| {
            (xs.contains(&x) && ys.contains(&y) && normalize(word) == expected).then_some(y)
        })
        .collect()
}

fn portrait_list_rows(tsv: &str, title: &str) -> Vec<usize> {
    let mut rows = title_rows(tsv, title, 135..170, PORTRAIT_ROWS);
    // In the compact list the ID begins at x=76, before the title
    // column. Tesseract can merge the two as "#34ba_Meros-Offline".
    // Only accept this exact cell shape. Count it alongside any separate
    // hits so duplicate rows still fail the uniqueness check.
    rows.extend(words(tsv).filter_map(|(x, y, word)| {
        if !(72..83).contains(&x) || !PORTRAIT_ROWS.contains(&y) {
            return None;
        }
        let (id, text) = word.trim().strip_prefix('#')?.split_once('_')?;
        (id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit()) && text == title).then_some(y)
    }));
    rows
}

fn check_list(tsv: &str, both: bool, display: Display) -> Result<()> {
    let rows = |text| match display {
        Display::Portrait => portrait_list_rows(tsv, text),
        // The right-hand details pane can repeat the same title. Only count the list.
        Display::Landscape => title_rows(tsv, text, 150..500, 155..470),
    };
    let first = rows(FIRST_ITEM);
    let second = rows(SECOND_ITEM);
    ensure!(
        first.len() == 1,
        "expected exactly one row for {FIRST_ITEM}"
    );
    if both {
        ensure!(
            second.len() == 1 && second[0].abs_diff(first[0]) >= 40,
            "expected a distinct second row"
        );
    } else {
        ensure!(second.is_empty(), "second item present before creation");
    }
    Ok(())
}

// The OCR-only list checks run without a raw frame. Cover three rows on both
// supported displays, including the last row at y=469 on API 35.
const PORTRAIT_ROWS: std::ops::Range<usize> = 195..518;

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn only_dedicated_manual_job_accepts_the_downloaded_asset() -> Result<()> {
        let mut args = Args {
            asset_id: "2381".into(),
            sha256: "aF".repeat(32),
        };
        let mut vars = std::collections::HashMap::from([
            ("GITHUB_ACTIONS", "true".into()),
            ("RUNNER_ENVIRONMENT", "github-hosted".into()),
            ("RUNNER_OS", "Linux".into()),
            ("RUNNER_ARCH", "X64".into()),
            ("GITHUB_EVENT_NAME", "workflow_dispatch".into()),
            ("GITHUB_REPOSITORY", REPO.into()),
            ("RUNNER_TEMP", "/home/runner/work/_temp".into()),
            (
                "GITHUB_WORKFLOW_REF",
                format!("{REPO}/.github/workflows/android-device.yml@refs/heads/main"),
            ),
            ("ASSET_ID", args.asset_id.clone()),
            ("EXPECTED_SHA256", args.sha256.clone()),
        ]);
        validate_job(|key| vars.get(key).cloned(), &args)?;
        for key in vars.keys() {
            assert!(
                validate_job(
                    |k| (k != *key).then(|| vars.get(k).cloned()).flatten(),
                    &args
                )
                .is_err()
            );
        }
        for (key, value) in [
            ("GITHUB_REPOSITORY", "fork/mcbtodo"),
            ("RUNNER_ENVIRONMENT", "self-hosted"),
            ("RUNNER_TEMP", "/tmp"),
            ("GITHUB_EVENT_NAME", "push"),
            ("RELEASE_TOKEN", "unexpected"),
            (
                "GITHUB_WORKFLOW_REF",
                "MCB-SMART-BOY/mcbtodo/.github/workflows/android-device.yml@refs/heads/Main",
            ),
            (
                "GITHUB_WORKFLOW_REF",
                "MCB-SMART-BOY/mcbtodo/.github/workflows/android-device.yml@refs/tags/main",
            ),
            (
                "GITHUB_WORKFLOW_REF",
                "MCB-SMART-BOY/mcbtodo/.github/workflows/other.yml@refs/heads/main",
            ),
        ] {
            let mut changed = vars.clone();
            changed.insert(key, value.into());
            assert!(validate_job(|k| changed.get(k).cloned(), &args).is_err());
        }
        args.asset_id = "10/other".into();
        vars.insert("ASSET_ID", args.asset_id.clone());
        assert!(validate_job(|key| vars.get(key).cloned(), &args).is_err());
        args.asset_id = "1".into();
        vars.insert("ASSET_ID", args.asset_id.clone());
        for value in [
            "a".repeat(63),
            "z".repeat(64),
            format!("{}\n", "f".repeat(64)),
        ] {
            args.sha256 = value.clone();
            vars.insert("EXPECTED_SHA256", value);
            assert!(validate_job(|key| vars.get(key).cloned(), &args).is_err());
        }
        Ok(())
    }

    #[test]
    fn require_one_private_regular_file_with_exact_digest() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().canonicalize()?.join("staged");
        fs::write(&path, "synthetic")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let sha = crate::engineering::digest(&path)?;
        check_digest(&path, &sha)?;
        let link = path.with_extension("link");
        symlink(&path, &link)?;
        assert!(check_digest(&link, &sha).is_err());
        fs::write(&path, "different")?;
        assert!(check_digest(&path, &sha).is_err());
        fs::write(&path, "synthetic")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(check_digest(&path, &sha).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        fs::hard_link(&path, path.with_extension("hard"))?;
        assert!(check_digest(&path, &sha).is_err());
        Ok(())
    }

    #[test]
    fn only_the_production_gpui_signature_identity_and_permission_are_allowed() -> Result<()> {
        let cert = format!(
            "Verified using v2 scheme (APK Signature Scheme v2): true\nNumber of signers: 1\nV3.0 Signer: certificate SHA-256 digest: {SIGNER}"
        );
        let info = format!(
            "package: name='{PACKAGE}' versionCode='12' versionName='0.17.2'\nlaunchable-activity: name='{GPUI}'\nminSdkVersion:'26'\ntargetSdkVersion:'37'\nnative-code: 'arm64-v8a' 'x86_64'\nuses-permission: name='android.permission.POST_NOTIFICATIONS'"
        );
        check_identity(&info, &cert)?;
        let test_signer = "ab".repeat(32);
        let fixture_cert = cert.replace(SIGNER, &test_signer);
        check_signer(&fixture_cert, &test_signer)?;
        assert!(check_signer(&fixture_cert, &"cd".repeat(32)).is_err());
        assert!(check_signer(&cert, &test_signer).is_err());
        assert!(check_identity(&info, &fixture_cert).is_err());
        for wrong in [
            cert.replace(SIGNER, "other"),
            cert.replace("signers: 1", "signers: 2"),
            cert.replace("true", "false"),
            format!("{cert}\nSigner #2 certificate SHA-256 digest: other"),
        ] {
            assert!(check_identity(&info, &wrong).is_err());
        }
        for wrong in [
            info.replace(PACKAGE, "other"),
            info.replace(GPUI, "other.Activity"),
            format!("{info}\ntestOnly='-1'"),
            info.replace("'12'", "'11'"),
            info.replace("0.17.2", "0.17.1"),
            info.replace("x86_64", "x86"),
            info.replace("arm64-v8a", "armeabi-v7a"),
            info.replace("'26'", "'25'"),
            info.replace("'37'", "'36'"),
            info.replace("POST_NOTIFICATIONS", "INTERNET"),
            format!("{info}\nuses-permission: name='android.permission.READ_CONTACTS'"),
            format!("{info}\nuses-implied-permission: name='android.permission.INTERNET'"),
            format!("{info}\napplication-debuggable"),
        ] {
            assert!(check_identity(&wrong, &cert).is_err());
        }
        Ok(())
    }

    #[test]
    fn sharing_a_foreground_activity_does_not_authorize_dialog_screenshots() -> Result<()> {
        let surface = format!(
            r#"<node index="0" package="{PACKAGE}" enabled="true" class="android.widget.FrameLayout" />"#
        );
        workbench_visible(&surface)?;
        assert!(workbench_visible("").is_err());
        assert!(workbench_visible(&surface.replace(PACKAGE, "foreign")).is_err());
        assert!(workbench_visible(&surface.replace("true", "false")).is_err());
        for id in ["alertTitle", "message", "button1", "button2", "button3"] {
            let dialog = format!(r#"{surface}<node index="1" resource-id="android:id/{id}" />"#);
            assert!(workbench_visible(&dialog).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_the_resumed_owner_and_original_process_and_task_count() -> Result<()> {
        let gpui = format!("{PACKAGE}/{GPUI}");
        let top = format!("    topResumedActivity=ActivityRecord{{83233231 u0 {gpui} t12}}");
        assert_eq!(resumed(&top)?, (gpui.as_str(), 12));
        let stale = top.replace("topResumedActivity=", "ResumedActivity: ");
        let home = "topResumedActivity=ActivityRecord{9387 u0 launcher/.Home t7}";
        assert_eq!(resumed(&format!("{stale}\n{home}"))?, ("launcher/.Home", 7));
        assert!(resumed(&top.replace("u0", "u10")).is_err());
        assert!(resumed(&top.replace(" t12", "")).is_err());
        assert!(resumed(&top.replace("topResumedActivity=", "mLastPausedActivity: ")).is_err());
        let original = Instance {
            pid: 1583,
            task: 12,
        };
        original.require(original)?;
        assert!(
            original
                .require(Instance {
                    pid: 1584,
                    ..original
                })
                .is_err()
        );
        assert!(
            original
                .require(Instance {
                    task: 13,
                    ..original
                })
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn rotation_needs_real_screen_dimensions_and_retained_rows() -> Result<()> {
        let frame = |width: u32, height: u32| {
            let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            header.extend(width.to_be_bytes());
            header.extend(height.to_be_bytes());
            header
        };
        let portrait = frame(720, 1348);
        let landscape = frame(1348, 720);
        Display::Portrait.check_png(&portrait)?;
        Display::Landscape.check_png(&landscape)?;
        assert!(Display::Portrait.check_png(&landscape).is_err());
        assert!(Display::Landscape.check_png(&portrait).is_err());
        assert!(Display::Landscape.check_png(&landscape[..20]).is_err());
        let first = "5\t1\t11\t1\t1\t4\t456\t286\t177\t18\t75.26\tMeros-Offline\n";
        let new = "5\t1\t10\t1\t1\t4\t456\t210\t181\t19\t85.61\tGPUI-Offline-After\n";
        let detail = "5\t1\t4\t1\t1\t1\t698\t290\t276\t27\t80.12\tMeros-Offline\n";
        assert!(check_list(detail, false, Display::Landscape).is_err());
        check_list(&format!("{first}{detail}"), false, Display::Landscape)?;
        check_list(first, false, Display::Landscape)?;
        check_list(&format!("{new}{first}"), true, Display::Landscape)?;
        assert!(check_list(first, true, Display::Landscape).is_err());
        assert!(check_list(first, false, Display::Portrait).is_err());
        assert!(check_list(&format!("{new}{first}{first}"), true, Display::Landscape).is_err());
        Ok(())
    }

    #[test]
    fn require_the_exact_verified_download_and_menu_position() -> Result<()> {
        let sha = "e3".repeat(32);
        let report = format!("{sha}  {ARCHIVE_PATH}");
        verified_download(&report, &sha)?;
        for wrong in [
            "".to_owned(),
            report.replace("e3", "11"),
            report.replace("Download", "Private"),
            format!("{report}\n{report}"),
            format!("{report}.bak"),
        ] {
            assert!(verified_download(&wrong, &sha).is_err());
        }
        let menu = "5\t1\t1\t1\t1\t1\t328\t200\t92\t20\t80.0\tAndroid\n";
        assert_eq!(backup_menu(menu, 164)?, (431, 260));
        assert_eq!(backup_menu(&menu.replace("200", "284"), 248)?, (431, 344));
        assert!(backup_menu(menu, 248).is_err());
        assert!(backup_menu(&menu.repeat(2), 164).is_err());
        assert!(backup_menu(&menu.replace("328", "100"), 164).is_err());
        Ok(())
    }

    #[test]
    fn saf_requires_a_unique_exact_file_in_the_system_picker() -> Result<()> {
        let docs = "com.android.documentsui";
        let save = format!(
            r#"<hierarchy>
<node index="0" resource-id="{docs}:id/breadcrumb_text" package="{docs}" text="Downloads"/>
<node index="1" resource-id="android:id/title" class="android.widget.EditText" text="{ARCHIVE_NAME}" package="{docs}" enabled="true"/>
<node index="2" resource-id="android:id/button1" class="android.widget.Button" package="{docs}" enabled="true" clickable="true" text="SAVE" bounds="[535,1174][695,1261]"/>
</hierarchy>"#
        );
        assert_eq!(document_picker(&save, docs, true)?, (615, 1217));
        for wrong in [
            save.replace("Downloads", "Cloud"),
            save.replace("SAVE", "REPLACE"),
            save.replace(ARCHIVE_NAME, "other.tar"),
            save.replace("true", "false"),
        ] {
            assert!(document_picker(&wrong, docs, true).is_err());
        }
        let open = format!(
            r#"<hierarchy>
<node index="0" resource-id="{docs}:id/item_root" package="{docs}" clickable="true" enabled="true" bounds="[43,428][353,832]">
<node index="1" resource-id="android:id/title" class="android.widget.TextView" package="{docs}" enabled="true" clickable="false" text="{ARCHIVE_NAME}" bounds="[134,753][331,787]"/>
</node></hierarchy>"#
        );
        assert_eq!(document_picker(&open, docs, false)?, (232, 770));
        for wrong in [
            open.repeat(2),
            open.replace("353,832", "353,650"),
            open.replace("true", "false"),
            open.replace(ARCHIVE_NAME, "mcbtodo-backup (1).tar"),
        ] {
            assert!(document_picker(&wrong, docs, false).is_err());
        }
        assert!(document_picker(&open.replace(docs, "other"), "other", false).is_err());
        Ok(())
    }

    #[test]
    fn restoration_binds_review_to_the_clean_snapshot_and_readback() -> Result<()> {
        let xml = |title: &str, text: &str, button: &str| {
            format!(
                r#"<hierarchy>
<node index="0" resource-id="android:id/alertTitle" class="android.widget.TextView" package="{PACKAGE}" text="{title}" enabled="true"/>
<node index="1" resource-id="android:id/message" class="android.widget.TextView" package="{PACKAGE}" text="{text}" enabled="true"/>
<node index="2" resource-id="android:id/button1" class="android.widget.Button" text="{button}" package="{PACKAGE}" enabled="true" clickable="true" bounds="[458,1042][650,1140]"/>
</hierarchy>"#
            )
        };
        let sha = "ab".repeat(32);
        let done = xml(
            "已回读并核对备份",
            &format!(
                "共 2 项工作。请另行保存摘要。全新安装时先选择「导入工作区」，核对摘要后再恢复。&#10;&#10;SHA-256&#10;{sha}"
            ),
            "完成",
        );
        assert_eq!(backup_confirmation(&done)?.1, sha);
        for wrong in [
            done.replace("共 2", "共 1"),
            done.replace("已回读并核对备份", "未能确认备份"),
            done.replace(&sha, "invalid"),
        ] {
            assert!(backup_confirmation(&wrong).is_err());
        }
        let root = "11111111-1111-4111-8111-111111111111";
        let epoch = "22222222-2222-4222-8222-222222222222";
        let new = "33333333-3333-4333-8333-333333333333";
        let nil = "00000000-0000-0000-0000-000000000000";
        let cursor =
            serde_json::json!({"root":root,"epoch":epoch,"seq":2,"digest":"cd".repeat(32)});
        let envelope = serde_json::json!({
            "version":1,
            "sha256":"ab".repeat(32),
            "snapshot":cursor,
            "source":{"package":"gpui","selection":null,"cursor":cursor,
                "decisions":{"pending":null,"retired":null,"acknowledged":null}}
        });
        let source = backup_source(&envelope.to_string())?;
        for (key, value) in [
            ("/version", serde_json::json!(2)),
            ("/sha256", serde_json::json!(null)),
            ("/sha256", serde_json::json!("xx".repeat(32))),
            ("/source/package", serde_json::json!("other")),
            ("/source/selection", serde_json::json!({})),
            ("/source/decisions/pending", serde_json::json!("pending")),
            ("/source/cursor/epoch", serde_json::json!(new)),
            ("/snapshot/root", serde_json::json!(new)),
        ] {
            let mut altered = envelope.clone();
            *altered.pointer_mut(key).unwrap() = value;
            assert!(backup_source(&altered.to_string()).is_err());
        }
        assert!(backup_source(&envelope.to_string().replace(&"cd".repeat(32), "bad")).is_err());
        let mut with_history = envelope.clone();
        with_history["source"]["history"] = serde_json::json!([{}]);
        assert!(backup_source(&with_history.to_string()).is_err());
        assert!(backup_source(&envelope.to_string().replace(root, nil)).is_err());
        assert!(backup_source(&envelope.to_string().replace(epoch, "invalid")).is_err());
        let restore = xml(
            "核对导入副本",
            &format!(
                "正式版备份&#10;工作区 {root}&#10;原世代 {epoch} · 版本 2&#10;新世代 {new}&#10;共 2 项工作。&#10;&#10;已保留 0 条以往迁移核对记录，仅供追溯，不会重发请求。恢复会更换世代。&#10;&#10;请与导出时的 SHA-256 核对&#10;{sha}&#10;&#10;请核对以上内容。确认后启用副本，原库保留。"
            ),
            "确认使用副本",
        );
        assert_eq!(review(&restore, &source, &sha)?, ((554, 1091), new.into()));
        for wrong in [
            restore.replace(&sha, &"ce".repeat(32)),
            restore.replace(root, new),
            restore.replace(epoch, root),
            restore.replace(new, epoch),
            restore.replace(new, nil),
            restore.replace("共 2", "共 1"),
            restore.replace("已保留 0", "已保留 1"),
            restore.replace(
                "请与导出时",
                "历史请求原文（只读）&#10;unexpected&#10;请与导出时",
            ),
            restore.replace("正式版备份", "其他来源"),
            restore.replace("原库保留", "删除原库"),
            restore.replace("版本 2", "版本 3"),
            restore.replace("确认使用副本", "稍后核对"),
            restore.replace("650,1140", "750,1140"),
            restore.replace(PACKAGE, "other"),
            restore.replace("true", "false"),
            restore.repeat(2),
        ] {
            assert!(review(&wrong, &source, &sha).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_a_restorable_system_keyboard_is_allowed() -> Result<()> {
        assert!(safe_ime("com.android.inputmethod.latin/.LatinIME"));
        for invalid in [
            "null",
            IME,
            "/x",
            "pkg/",
            "p/a/b",
            "p/a x",
            "p/a;exit",
            "p/$(other)",
        ] {
            assert!(!safe_ime(invalid));
        }
        Ok(())
    }

    #[test]
    fn keyboard_targets_follow_visible_keys_and_reject_navigation_overlap() -> Result<()> {
        let screen = |caption: usize, rows: usize, keys: usize, labels: bool| {
            let mut raw = vec![0u8; 16 + WIDTH * HEIGHT * 4];
            for (i, v) in [WIDTH as u32, HEIGHT as u32, 1].iter().enumerate() {
                raw[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            }
            let mut paint = |x: usize, y: usize, w: usize, h: usize, rgb: [u8; 4]| {
                for py in y..(y + h).min(HEIGHT) {
                    for px in x..x + w {
                        let offset = 16 + (py * WIDTH + px) * 4;
                        raw[offset..offset + 4].copy_from_slice(&rgb);
                    }
                }
            };
            paint(560, caption - 12, 24, 24, [255, 205, 0, 255]);
            for row in 0..rows {
                let top = caption + 35 + row * 109;
                for left in [18, 192, 366, 541].into_iter().take(keys) {
                    paint(left, top, 160, 90, [214, 215, 215, 255]);
                    if labels {
                        paint(left + 46, top + 36, 68, 18, [48, 50, 59, 255]);
                    }
                }
            }
            raw
        };
        for (caption, count) in [(1112, 1), (1003, 2), (1082, 1)] {
            let center = caption + 80 + (count - 1) * 109;
            assert_eq!(
                keyboard_keys(&screen(caption, count, 4, true))?,
                [(98, center), (272, center), (446, center), (621, center)]
            );
        }
        for frame in [
            screen(1178, 1, 4, true),
            screen(1112, 1, 3, true),
            screen(1112, 1, 4, false),
            screen(1112, 0, 4, true),
        ] {
            assert!(keyboard_keys(&frame).is_err());
        }
        Ok(())
    }

    #[test]
    fn keyboard_caption_cannot_substitute_for_a_composed_or_committed_title() -> Result<()> {
        let mut raw = vec![0u8; 16 + WIDTH * HEIGHT * 4];
        for (i, v) in [WIDTH as u32, HEIGHT as u32, 1].iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        raw[16..].fill(255);
        let paint = |raw: &mut [u8],
                     xs: std::ops::Range<usize>,
                     ys: std::ops::Range<usize>,
                     color: [u8; 4]| {
            for y in ys {
                for x in xs.clone() {
                    let i = 16 + 4 * (WIDTH * y + x);
                    raw[i..i + 4].copy_from_slice(&color);
                }
            }
        };
        let yellow = [255, 209, 56, 255];
        paint(&mut raw, 582..606, 1167..1191, yellow);
        assert!(keyboard_keys(&raw).is_err());
        let title = "5\t1\t1\t1\t1\t1\t86\t543\t149\t24\t91\t安卓排程验证\n";
        let caption = title.replace("543", "1166");
        assert!(chinese_title(&raw, title, TextStage::Committed).is_err());
        paint(&mut raw, 239..264, 543..568, yellow);
        chinese_title(&raw, title, TextStage::Committed)?;
        assert!(chinese_title(&raw, &caption, TextStage::Committed).is_err());
        assert!(chinese_title(&raw, title, TextStage::Composing).is_err());
        paint(&mut raw, 84..268, 569..571, [35, 41, 48, 255]);
        chinese_title(&raw, title, TextStage::Composing)?;
        assert!(chinese_title(&raw, title, TextStage::Committed).is_err());
        assert!(chinese_title(&raw, &title.repeat(2), TextStage::Composing).is_err());
        assert!(chinese_title(&raw, title, TextStage::List).is_err());
        for toolbar in [164, 248] {
            for row in 1..=3 {
                raw[16..].fill(255);
                paint(
                    &mut raw,
                    625..682,
                    toolbar - 31..toolbar + 31,
                    [74, 91, 203, 255],
                );
                let y = toolbar + 79 + (row - 1) * 76;
                paint(&mut raw, 279..302, y - 10..y + 12, yellow);
                let list = format!(
                    "5\t1\t1\t1\t1\t1\t155\t{}\t149\t24\t91\t安卓排程验证\n",
                    y - 10
                );
                chinese_title(&raw, &list, TextStage::List)?;
                // The toolbar can remain visible behind the create sheet. A title
                // and emoji on that sheet are not evidence of a submitted row.
                paint(&mut raw, 526..669, 588..650, [74, 91, 203, 255]);
                assert!(chinese_title(&raw, &list, TextStage::List).is_err());
                paint(&mut raw, 526..669, 588..650, [255; 4]);
                assert!(chinese_title(&raw, &caption, TextStage::List).is_err());
                assert!(chinese_title(&raw, &list.repeat(2), TextStage::List).is_err());
                paint(&mut raw, 279..302, 960..982, yellow);
                paint(&mut raw, 279..302, y - 10..y + 12, [255; 4]);
                assert!(chinese_title(&raw, &list, TextStage::List).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_new_avd_display_profile_is_replaced() {
        let ini = "hw.lcd.width = 1080\nhw.lcd.height=2400\nskin.name=Pixel_6\nskin.path=old\nhw.lcd.density=420\nhw.keyboard=yes\nimage.sysdir.1=system-images/android-35/google_apis/x86_64/\n";
        let updated = display_config(ini);
        assert_eq!(display_config(&updated), updated);
        assert!(
            !updated.contains("1080") && !updated.contains("2400") && !updated.contains("Pixel_6")
        );
        for line in [
            "hw.lcd.width=720",
            "hw.lcd.height=1348",
            "hw.lcd.density=290",
            "skin.name=720x1348",
            "skin.path=720x1348",
            "hw.keyboard=yes",
            "image.sysdir.1=system-images/android-35/google_apis/x86_64/",
        ] {
            assert!(updated.lines().any(|s| s == line));
        }
    }

    #[test]
    fn refuse_existing_extra_physical_or_replaced_devices() -> Result<()> {
        let serial = "List of devices attached\nemulator-5554 device product:sdk transport_id:2\n";
        assert_eq!(transport(serial)?, "2");
        for list in [
            serial.replace("5554", "5556"),
            serial.replace("emulator-5554", "usb"),
            serial.replace(" device ", " offline "),
            format!("{serial}extra device transport_id:8\n"),
            serial.replace("transport_id:2", ""),
        ] {
            assert!(transport(&list).is_err());
        }
        let props = "[ro.kernel.qemu]: [1]\n[ro.product.cpu.abi]: [x86_64]\n[ro.build.version.sdk]: [35]\n[sys.boot_completed]: [1]\n[qemu.mcbtodo]: [unique_job]";
        check_phone(props, "unique_job")?;
        check_phone(
            &props.replace("qemu.mcbtodo", "ro.boot.qemu.avd_name"),
            "unique_job",
        )?;
        for piece in [
            "ro.kernel.qemu",
            "x86_64",
            "35",
            "sys.boot_completed",
            "unique_job",
        ] {
            assert!(check_phone(&props.replace(piece, "other"), "unique_job").is_err());
        }
        Ok(())
    }

    #[test]
    fn new_workspace_and_restore_use_distinct_controls_only_on_an_empty_install() -> Result<()> {
        let xml = format!(
            r#"<hierarchy>
<node index="0" resource-id="android:id/alertTitle" text="开始使用 mcbtodo" class="android.widget.TextView" package="{PACKAGE}" enabled="true"/>
<node index="1" resource-id="android:id/message" text="本机尚未建立工作区。如需恢复正式版备份，请选择「导入工作区」。已有工作区不能被导入覆盖。" class="android.widget.TextView" package="{PACKAGE}" enabled="true"/>
<node index="2" resource-id="android:id/button1" text="新建本地工作区" class="android.widget.Button" package="{PACKAGE}" enabled="true" clickable="true" bounds="[433,757][650,855]"/>
<node index="3" resource-id="android:id/button2" text="导入工作区" class="android.widget.Button" package="{PACKAGE}" enabled="true" clickable="true" bounds="[266,757][433,855]"/>
</hierarchy>"#
        );
        assert_eq!(welcome(&xml, false)?, (541, 806));
        assert_eq!(welcome(&xml, true)?, (349, 806));
        for wrong in [
            xml.replace(PACKAGE, "other"),
            xml.replace("本机尚未", "已经"),
            xml.replace("不能被", "允许"),
            xml.replace("true", "false"),
            xml.replace("button2", "button1"),
            xml.repeat(2),
        ] {
            assert!(welcome(&wrong, true).is_err());
            assert!(welcome(&wrong, false).is_err());
        }
        let button = format!(
            r#"<node index="0" class="android.view.View" package="{PACKAGE}" enabled="true">
<node index="4" text="" class="android.widget.Button" package="{PACKAGE}" content-desc="新建第一项工作" clickable="true" enabled="true" bounds="[109,729][682,801]"/></node>"#
        );
        for (label, rect, point) in [
            ("新建第一项工作", "[35,682][685,754]", (360, 718)),
            ("工作项", "[507,140][606,186]", (556, 163)),
            ("更多视图与命令", "[666,61][709,104]", (687, 82)),
        ] {
            let node = button
                .replace("新建第一项工作", label)
                .replace("[109,729][682,801]", rect);
            assert_eq!(workbench_button(&node, label)?, point);
            assert!(workbench_button(&node.repeat(2), label).is_err());
            assert!(workbench_button(&node.replace("true", "false"), label).is_err());
        }
        for wrong in [
            button.replace(PACKAGE, "other"),
            button.replace("新建第一项工作", "其他"),
            button.replace("true", "false"),
            button.replace("682,801", "740,801"),
            button.repeat(2),
            format!("{xml}{button}"),
        ] {
            assert!(workbench_button(&wrong, "新建第一项工作").is_err());
        }
        Ok(())
    }

    #[test]
    fn locate_only_unambiguous_buttons_after_keyboard_resize() -> Result<()> {
        let mut raw = vec![0_u8; 16 + WIDTH * HEIGHT * 4];
        for (i, v) in [WIDTH as u32, HEIGHT as u32, 1].iter().enumerate() {
            raw[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert!(locate_button(&raw, Button::Create).is_err());
        for (xs, ys) in [
            (625..683, 133..195),
            (513..656, 381..383),
            (513..656, 525..587),
        ] {
            for y in ys {
                for x in xs.clone() {
                    let i = 16 + (y * WIDTH + x) * 4;
                    raw[i..i + 4].copy_from_slice(&[80, 91, 209, 255]);
                }
            }
        }
        assert_eq!(locate_button(&raw, Button::Add)?, (655, 164));
        assert_eq!(locate_button(&raw, Button::Create)?, (584, 556));
        let first = 16 + 133 * WIDTH * 4..16 + 195 * WIDTH * 4;
        raw.copy_within(first.clone(), 16 + 217 * WIDTH * 4);
        assert!(locate_button(&raw, Button::Add).is_err());
        raw[first].fill(0);
        assert_eq!(locate_button(&raw, Button::Add)?, (655, 248));
        // A partial strip intersecting the window must not masquerade as a button.
        raw.copy_within(
            16 + 217 * WIDTH * 4..16 + 279 * WIDTH * 4,
            16 + 250 * WIDTH * 4,
        );
        raw[16 + 217 * WIDTH * 4..16 + 250 * WIDTH * 4].fill(0);
        assert!(locate_button(&raw, Button::Add).is_err());
        raw.copy_within(
            16 + 525 * WIDTH * 4..16 + 587 * WIDTH * 4,
            16 + 784 * WIDTH * 4,
        );
        assert!(locate_button(&raw, Button::Create).is_err());
        assert!(locate_button(&raw[..16], Button::Create).is_err());
        Ok(())
    }

    #[test]
    fn merged_id_and_title_are_confined_to_the_list_and_counted_once() -> Result<()> {
        let new = "5\t1\t1\t1\t5\t4\t148\t318\t181\t19\t91.038666\tGPUI-Offline-After\n";
        let first = "5\t1\t1\t1\t6\t3\t76\t394\t250\t18\t0.000000\t#34ba_Meros-Offline\n";
        let pair = format!("{new}{first}");
        check_list(&pair, true, Display::Portrait)?;
        assert!(check_list(&pair, true, Display::Landscape).is_err());
        for bad in [
            pair.replace("76", "34"),
            pair.replace("394", "720"),
            pair.replace("34ba", "34bg"),
            pair.replace("34ba", "34b"),
            pair.replace("34ba", "34ba0"),
            pair.replace('#', ""),
            pair.replace('_', "-"),
            pair.replace("Meros", "Other"),
            pair.replace(FIRST_ITEM, &format!("{FIRST_ITEM}Extra")),
            format!("{pair}{}", first.replace("76", "149").replace("#34ba_", "")),
        ] {
            assert!(check_list(&bad, true, Display::Portrait).is_err());
        }
        Ok(())
    }

    #[test]
    fn compact_work_list_only_counts_the_two_distinct_title_cells() -> Result<()> {
        let first = "5\t1\t1\t1\t1\t1\t149\t233\t138\t22\t93\tMeros-Offline\n";
        let second = "5\t1\t1\t1\t2\t1\t148\t309\t225\t22\t95\tGPUI-Offline-After\n";
        let list = format!("{first}{second}");
        check_list(first, false, Display::Portrait)?;
        check_list(&list, true, Display::Portrait)?;
        for wrong in [
            list.replace("149", "76"),
            list.replace("309", "233"),
            list.repeat(2),
        ] {
            assert!(check_list(&wrong, true, Display::Portrait).is_err());
        }
        Ok(())
    }

    #[test]
    fn keyboard_and_details_cannot_satisfy_list_assertions() -> Result<()> {
        let new = "5\t1\t10\t1\t1\t4\t148\t234\t181\t19\t85.61\tGPUI-Offline-After\n";
        let first = "5\t1\t11\t1\t1\t4\t149\t310\t177\t18\t75.26\tMeros-Offline\n";
        let both = format!("{new}{first}");
        check_list(first, false, Display::Portrait)?;
        check_list(&both, true, Display::Portrait)?;
        assert!(check_list(&both, false, Display::Portrait).is_err());
        for wrong in [
            new.to_owned(),
            first.to_owned(),
            both.replace("310", "234"),
            both.replace("148", "35"),
            both.replace("148", "86"),
            both.replace("Meros", "Other"),
            format!("{both}{first}"),
        ] {
            assert!(check_list(&wrong, true, Display::Portrait).is_err());
        }
        Ok(())
    }
}
