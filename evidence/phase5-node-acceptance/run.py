"""Run #64 acceptance on Linux with the repository's offline Cargo cache."""

import argparse
from contextlib import contextmanager
import ctypes
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import shlex
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import traceback


BASELINE = "bf93e4e0e41cbbe54a5d1aa60d657d3af39edf58"
ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests/fixtures"
INPUTS = FIXTURES / "workflow-node-acceptance"


def restrict_network():
    """Deny INET and other network sockets for this process and its descendants."""
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(38, 1, 0, 0, 0) != 0:  # PR_SET_NO_NEW_PRIVS
        raise OSError(ctypes.get_errno(), "setting no_new_privs")
    seccomp = ctypes.CDLL("libseccomp.so.2")

    class Comparison(ctypes.Structure):
        _fields_ = [
            ("arg", ctypes.c_uint),
            ("op", ctypes.c_int),
            ("datum_a", ctypes.c_uint64),
            ("datum_b", ctypes.c_uint64),
        ]

    seccomp.seccomp_init.argtypes = [ctypes.c_uint32]
    seccomp.seccomp_init.restype = ctypes.c_void_p
    seccomp.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
    seccomp.seccomp_rule_add_array.argtypes = [
        ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int,
        ctypes.c_uint, ctypes.POINTER(Comparison),
    ]
    seccomp.seccomp_load.argtypes = [ctypes.c_void_p]
    seccomp.seccomp_release.argtypes = [ctypes.c_void_p]
    ctx = seccomp.seccomp_init(0x7FFF0000)  # SCMP_ACT_ALLOW
    assert ctx, "seccomp_init failed"
    try:
        def deny(name, comparisons=()):
            number = seccomp.seccomp_syscall_resolve_name(name)
            assert number >= 0, f"unknown seccomp syscall {name}"
            array = (Comparison * len(comparisons))(*comparisons)
            assert seccomp.seccomp_rule_add_array(
                ctx, 0x00050000 | errno.EPERM, number, len(array), array,
            ) == 0, f"could not install rule for {name}"

        # Unix IPC uses the disposable workspace. Bubblewrap needs NETLINK_ROUTE
        # to bring up loopback inside its private network namespace.
        equal, not_equal, greater = 4, 1, 6  # SCMP_CMP_EQ, SCMP_CMP_NE, SCMP_CMP_GT
        for family in range(socket.AF_NETLINK):
            if family != socket.AF_UNIX:
                deny(b"socket", (Comparison(0, equal, family, 0),))
        deny(b"socket", (Comparison(0, greater, socket.AF_NETLINK, 0),))
        deny(b"socket", (
            Comparison(0, equal, socket.AF_NETLINK, 0),
            Comparison(2, not_equal, socket.NETLINK_ROUTE, 0),
        ))
        deny(b"io_uring_setup")
        assert seccomp.seccomp_load(ctx) == 0, "seccomp_load failed"
    finally:
        seccomp.seccomp_release(ctx)
    for family in (socket.AF_INET, socket.AF_INET6):
        try:
            with socket.socket(family):
                raise AssertionError(f"network socket allowed for family {family}")
        except OSError as error:
            assert error.errno == errno.EPERM, error
    with socket.socket(socket.AF_UNIX):
        pass


class Runner:
    def __init__(self, out, temporary):
        self.out = out
        self.logs = (out / "transcript.log").open("wb")
        self.receipts = (out / "commands.jsonl").open("w")
        self.home = temporary / "home"
        self.home.mkdir()
        self.vault = self.home / ".mcbtodo/vault"
        self.bin_dir = ROOT / "target/debug"
        real_home = Path.home()
        cargo_home = Path(os.environ.get("CARGO_HOME", real_home / ".cargo"))
        self.env = {
            "HOME": str(self.home),
            "CARGO_HOME": str(cargo_home),
            "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(real_home / ".rustup")),
            "PATH": f"{cargo_home / 'bin'}:/usr/local/bin:/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "TERM": "xterm-256color",
            "TZ": "Asia/Shanghai",
            "TMPDIR": "/tmp",
            "CARGO_NET_OFFLINE": "true",
            "CARGO_TARGET_DIR": str(ROOT / "target"),
            "MCBTODO_REQUIRE_SANDBOX": "1",
        }

    def log(self, line):
        self.logs.write((line + "\n").encode())
        self.logs.flush()

    def record(self, label, args, status):
        self.receipts.write(json.dumps({
            "label": label, "argv": list(map(str, args)), "exit": status,
        }) + "\n")
        self.receipts.flush()

    def command(self, label, *args, expected=0, stderr_contains=None, quiet=False):
        if not quiet:
            print(label, flush=True)
        self.log(f"\n[{label}] $ {shlex.join(map(str, args))}")
        with subprocess.Popen(
            args, cwd=ROOT, env=self.env, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True,
        ) as process:
            try:
                stdout, stderr = process.communicate(timeout=600)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                stdout, stderr = process.communicate()
        self.record(label, args, process.returncode)
        for stream, data in (("stdout", stdout), ("stderr", stderr)):
            self.log(f"[{stream}]")
            self.logs.write(data)
            self.log("")
        self.log(f"[exit {process.returncode}]")
        if expected is not None:
            assert process.returncode == expected, (label, process.returncode, stderr[-1000:])
        if stderr_contains:
            assert stderr_contains.encode() in stderr, (label, stderr)
        return stdout, process.returncode

    def cli(self, label, *args, **kwargs):
        return self.command(label, self.bin_dir / "mcbtodo", *args, **kwargs)[0]

    def cargo(self, label, *args, **kwargs):
        return self.command(label, "cargo", *args, **kwargs)[0]

    @contextmanager
    def daemon(self, label):
        args = [self.bin_dir / "mcbtodo-daemon"]
        self.log(f"\n[{label}] $ {shlex.join(map(str, args))}")
        with tempfile.TemporaryFile() as output, subprocess.Popen(
            args, cwd=ROOT, env=self.env, stdin=subprocess.DEVNULL,
            stdout=output, stderr=output, start_new_session=True,
        ) as process:
            try:
                for _ in range(50):
                    assert process.poll() is None, (label, process.returncode)
                    _, status = self.command(
                        f"{label}/ready", self.bin_dir / "mcbtodo",
                        "timer", "status", "--json", expected=None, quiet=True,
                    )
                    if status == 0:
                        break
                    time.sleep(0.1)
                else:
                    raise AssertionError(f"{label} did not become ready")
                yield
                assert process.poll() is None, (label, process.returncode)
            finally:
                if process.poll() is None:
                    process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                self.record(label, args, process.returncode)
                output.seek(0)
                self.logs.write(output.read())
                self.log(f"\n[{label} exit {process.returncode}]")

    def await_run(self, label, run_id, state):
        for _ in range(50):
            run = json.loads(self.cli(label, "workflow", "inspect", run_id, quiet=True))
            if run["state"] == state:
                return run
            assert run["state"] not in {"succeeded", "failed", "cancelled", "outcome_unknown"}, run
            time.sleep(0.1)
        raise AssertionError(f"{run_id} did not reach {state}")


def inventory(directory):
    return {
        str(path.relative_to(directory)): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in directory.rglob("*.md")
    }


def execute_measurement(runner, workspace):
    """Exercise real Bash success/failure with the published bytes and no Vault writes."""
    runner.cli("init", "init")
    shutil.copytree(FIXTURES / "vault", runner.vault, dirs_exist_ok=True)
    runner.cli("validate-vault", "validate")
    before = inventory(runner.vault)
    draft = workspace / "measure"
    shutil.copytree(INPUTS, draft)
    graph = draft / "measure.yaml"
    source = graph.read_text()
    runner.cli("measure-validate", "workflow", "validate", graph)
    good = runner.cli("measure-publish", "workflow", "publish", graph).decode().strip()
    graph.write_text(source.replace("value: 12}", "value: 0}"))
    bad = runner.cli("measure-bad-publish", "workflow", "publish", graph).decode().strip()
    assert good != bad and all(re.fullmatch(r"[0-9a-f]{64}", rev) for rev in (good, bad))
    shutil.rmtree(draft)
    with runner.daemon("measurement-daemon"):
        def execute(label, revision, suffix, state):
            run_id = f"64000000-0000-4000-8000-{suffix:012d}"
            run = json.loads(runner.cli(
                label, "workflow", "run", revision, "--run-id", run_id,
            ))
            assert run["id"] == run_id and run["revision"] == revision, run
            return runner.await_run(f"{label}-inspect", run_id, state)

        denied = execute("measure-denied", good, 1, "failed")
        assert denied["step_count"] == 0 and "authorization" in denied["detail"], denied
        for label, revision in (("measure-good", good), ("measure-bad", bad)):
            runner.cli(f"{label}-authorize", "workflow", "authorize-script", revision, "measure")
            success = label == "measure-good"
            run = execute(label, revision, 2 if success else 3, "succeeded")
            assert run["step_count"] == 5, run
            step = json.loads(runner.cli(
                f"{label}-trace-0", "workflow", "trace", run["id"], "0",
            ))
            assert step["trace"]["node"] == "measure", step
            if success:
                assert step["trace"]["status"] == "succeeded", step
                assert step["trace"]["outputs"] == {"total": 36}, step
                artifact = json.loads(runner.cli(
                    "measure-logs", "workflow", "artifact", run["id"], "0",
                ))
                assert artifact == {"stdout": "samples=12 total=36\n", "stderr": ""}, artifact
            else:
                assert step["trace"]["status"] == "failed", step
                assert "exit status: 23" in step["trace"]["reason"], step
            visited = {}
            for index in range(1, run["step_count"]):
                result = json.loads(runner.cli(
                    f"{label}-trace-{index}", "workflow", "trace", run["id"], str(index),
                ))
                trace = result["trace"]
                visited[trace["node"]] = (index, trace["status"], trace.get("outcome"))
            selected = "report" if success else "diagnostic"
            assert visited[selected][1] == "succeeded", visited
            assert visited["below"][1] == "skipped", visited
            assert visited["diagnostic" if success else "report"][1] == "skipped", visited
            assert visited["check"][1:] == (
                ("succeeded", "true") if success else ("skipped", None)
            ), visited
            report = runner.cli(
                f"{label}-report", "workflow", "artifact", run["id"], str(visited[selected][0]),
            )
            assert report == (
                b"# Synthetic measurement verified" if success else b"# Measurement rejected"
            ), report
    assert inventory(runner.vault) == before, "measurement changed Vault Markdown bytes"
    runner.log("[assertion] measurement Vault Markdown inventory unchanged")


def wiring_probes(runner, workspace):
    probe = INPUTS / "v2-entry-probe.yaml"
    before = runner.cli("revision-list-before-probes", "workflow", "revisions")
    for command in ("validate", "publish"):
        runner.cli(f"v2-{command}", "workflow", command, probe, expected=1,
                   stderr_contains="mcbtodo.workflow/v2")
    runner.cli("workflow-help", "workflow", "--help")
    draft = workspace / "probe.yaml"
    prefix = probe.read_text().split("nodes:\n")[0]
    prefix = prefix.replace("mcbtodo.workflow/v2", "mcbtodo.workflow/v1")
    actions = (
        "work.query", "work.create", "work.update", "work.complete", "work.assign",
        "calendar.query", "calendar.find_slot", "calendar.create_event",
        "focus.start", "focus.report", "artifact.create", "artifact.read",
        "notification.send", "http.request", "file.read", "git.status",
        "github.issue.list", "agent.analyze", "agent.plan", "agent.propose",
    )
    for action in actions:
        draft.write_text(prefix + f"nodes:\n  report: {{kind: action, action: {action}, action_version: 1}}\n")
        runner.cli(f"action/{action}", "workflow", "validate", draft, expected=1,
                   stderr_contains=f"unknown Action `{action}@1`")
    for kind in (
        "if", "switch", "map", "for_each", "join", "merge",
        "wait", "call_workflow", "retry", "catch", "emit_event", "return",
    ):
        draft.write_text(prefix + f"nodes:\n  report: {{kind: {kind}}}\n")
        runner.cli(f"control/{kind}", "workflow", "validate", draft, expected=1,
                   stderr_contains=f"unknown variant `{kind}`")
    assert before == runner.cli("revision-list-after-probes", "workflow", "revisions")

    # Place hash-valid bytes in the disposable store to exercise daemon loading
    # independently of CLI validation. This envelope is the known v1 format.
    snapshot = json.dumps({
        "schema": "mcbtodo.workflow-revision/v1", "graph": probe.read_text(), "scripts": {},
    }, separators=(",", ":")).encode()
    revision = hashlib.sha256(snapshot).hexdigest()
    revisions = runner.home / ".mcbtodo/state/workflows/revisions"
    with (revisions / f"{revision}.json").open("xb") as path:
        path.write(snapshot)
    with runner.daemon("wiring-daemon"):
        run_id = "64000000-0000-4000-8000-000000000004"
        runner.cli("v2-runtime-load", "workflow", "run", revision, "--run-id", run_id,
                   expected=1, stderr_contains="mcbtodo.workflow/v2")
        runner.cli("v2-runtime-inspect", "workflow", "inspect", run_id,
                   expected=1, stderr_contains="Unknown run")

        draft.write_text(prefix + 'nodes:\n  report: {kind: script, runner: python, '
                         'source: inert.py, timeout_seconds: 5, capabilities: []}\n')
        (workspace / "inert.py").write_bytes(b"")
        python_revision = runner.cli("python-publish", "workflow", "publish", draft).decode().strip()
        runner.cli("python-authorize", "workflow", "authorize-script", python_revision, "report")
        run_id = "64000000-0000-4000-8000-000000000005"
        runner.cli("python-run", "workflow", "run", python_revision, "--run-id", run_id)
        run = runner.await_run("python-inspect", run_id, "failed")
        assert run["step_count"] == 0
        assert "Python runner is not available in the isolation profile" in run["detail"], run


def clean(runner, label):
    status, _ = runner.command(label, "git", "status", "--porcelain=v1", "--untracked-files=all")
    assert not status, status
    status, _ = runner.command(f"{label}-vaults", "git", "status", "--porcelain=v1",
                               "--ignored", "--", "examples/vault", "tests/fixtures")
    assert not status, status


def accept(runner, workspace, args):
    runner.command("head", "git", "rev-parse", "HEAD")
    runner.command("linux", "uname", "-smr")
    runner.command("rustc", "rustc", "-V")
    runner.command("cargo", "cargo", "-V")
    runner.command("bubblewrap", "bwrap", "--version")
    runner.command("nushell", "nu", "--version")
    runner.command("baseline-ancestry", "git", "merge-base", "--is-ancestor", BASELINE, "HEAD")
    clean(runner, "before")
    if not args.regression_only:
        runner.command("baseline-product-tree", "git", "diff", "--exit-code", BASELINE,
                       "HEAD", "--", "Cargo.toml", "Cargo.lock", ".cargo", "apps", "crates", "xtask")
    failures = []
    try:
        packages = ["-p", "mcbtodo", "-p", "mcbtodo-daemon", "-p", "mcbtodo-worker"]
        runner.cargo("build", "build", "--locked", *packages)
        runner.cargo("agent-validate", "xtask", "agent", "validate")
        check_output, check = runner.command(
            "workspace-check", "cargo", "xtask", "check", expected=None,
        )
        if check:
            relay = b"model_relay::tests::streams_in_both_directions_and_propagates_half_close"
            failed = re.findall(rb"^test (.+) \.\.\. FAILED$", check_output, re.MULTILINE)
            assert failed == [relay] and b"PermissionDenied" in check_output, (
                "workspace check failed outside the offline loopback exception", check,
            )
            runner.cargo("workspace-offline-tests", "test", "--locked", "--workspace",
                         "--", "--skip", "streams_in_both_directions_and_propagates_half_close")
        example = workspace / "example-vault"
        shutil.copytree(ROOT / "examples/vault", example)
        runner.cargo("example-validate", "run", "--locked", "--", "--vault", example,
                     "--timezone", "Asia/Shanghai", "validate")

        execute_measurement(runner, workspace)
        if not args.regression_only:
            wiring_probes(runner, workspace)
        build = ("--bin-dir", runner.bin_dir)
        history = ["--baseline-bin-dir", args.baseline_bin_dir] if args.baseline_bin_dir else []
        runner.cargo("v1-history", "xtask", "smoke-workflow-history", *build, *history)
        runner.cargo("action-registry", "xtask", "smoke-action-registry", *build)
        runner.cargo("v2-types", "test", "--locked", "-p", "mcbtodo-workflow",
                     "--test", "v2_types_and_expr", "--", "--nocapture")
        runner.cargo("v2-api-query", "test", "--locked", "-p", "mcbtodo-application",
                     "--test", "workflow_v2_work_query", "--", "--nocapture")
        runner.cargo("effect-crash-build", "build", "--locked", "-p", "mcbtodo-daemon",
                     "--features", "effect-crash-test")
        try:
            runner.cargo("effect-receipts", "xtask", "smoke-effect-receipts", *build)
        finally:
            runner.cargo("rebuild-default", "build", "--locked", *packages)
        runner.cargo("sandbox", "xtask", "smoke", *build, "--sandbox")
    except Exception as error:
        failures.append(error)
        raise
    finally:
        # A smoke failure must still leave the source Vault and workspace clean.
        try:
            runner.command("diff-check", "git", "diff", "--check")
            clean(runner, "after")
        except Exception:
            if not failures:
                raise
            runner.log(traceback.format_exc())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="new log directory outside tracked paths")
    parser.add_argument("--baseline-bin-dir", type=Path, help="optional a429008 debug binaries for history")
    parser.add_argument("--regression-only", action="store_true", help="skip baseline-only wiring probes")
    args = parser.parse_args()
    if args.baseline_bin_dir:
        args.baseline_bin_dir = args.baseline_bin_dir.resolve(strict=True)
    args.out.mkdir(parents=True)
    restrict_network()
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    if not __debug__:
        raise RuntimeError("run with Python assertions enabled")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="p5n-") as directory:
        workspace = Path(directory)
        runner = Runner(args.out.resolve(), workspace)
        runner.log("[preflight] seccomp denied INET/INET6; Unix IPC available; Cargo offline")
        try:
            accept(runner, workspace, args)
        except Exception:
            runner.log(traceback.format_exc())
            raise
        finally:
            runner.logs.close()
            runner.receipts.close()


if __name__ == "__main__":
    main()
