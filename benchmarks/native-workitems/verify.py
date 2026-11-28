"""Verify the fixed fixture twice and read it with release mcbtodo binaries."""

import argparse
from collections import Counter, defaultdict
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from uuid import UUID

from generate import TIMEZONE, digest_lines, json_line, tree_digest, write_json


DETAIL_FIELDS = ("estimated_minutes", "planned_time", "active_period", "deadline",
                 "time_blocks", "depends_on", "workflow_revision", "evidence")
ADDED_FIELDS = {"active_period", "deadline", "time_blocks"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def json_lines(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def exact_ids(rows, expected):
    counts = Counter(row["id"] for row in rows)
    missing = expected - counts.keys()
    extra = counts.keys() - expected
    duplicates = [uid for uid, count in counts.items() if count > 1]
    require(not (missing or extra or duplicates),
            f"IDs differ: missing={sorted(missing)[:5]}, extra={sorted(extra)[:5]}, "
            f"duplicates={duplicates[:5]}")


def verify_inventory(dataset, manifest):
    rows = json_lines(dataset / "inventory.jsonl")
    by_id = {row["id"]: row for row in rows}
    paths = set()
    for row in rows:
        uid, fields = row["id"], row["fields"]
        require(UUID(uid).version == 5 and fields["id"] == uid, f"Invalid UUID {uid}")
        path = row["path"]
        require(path not in paths, f"Duplicate path {path}")
        paths.add(path)
        document = (dataset / "vault" / path).read_bytes()
        require(sha256(document).hexdigest() == row["revision"], f"Invalid revision {path}")
        if row["source"] != "native":
            continue

        depth = row["native_depth"]
        scope = row["project_id"]
        require(depth in range(4) and row["depth"] == depth + bool(scope), f"Depth {uid}")
        require(scope is None or by_id[scope]["source"] == "project", f"Project {uid}")
        if depth == 0:
            require("parent_id" not in fields and fields.get("project_id") == scope, f"Root {uid}")
        else:
            parent = by_id[fields["parent_id"]]
            require("project_id" not in fields and parent["project_id"] == scope
                    and parent["native_depth"] == depth - 1 and parent["group"] == row["group"],
                    f"Parent or project inheritance {uid}")
        dependencies = fields.get("depends_on", [])
        require(len(dependencies) == len(set(dependencies)), f"Duplicate dependency {uid}")
        for predecessor in dependencies:
            target = by_id[predecessor]
            # A strictly decreasing depth proves acyclicity without trusting an edge count.
            require(target["group"] == row["group"] and target["native_depth"] < depth,
                    f"Dependency escapes group or does not precede {uid}")
    exact_ids(rows, by_id.keys())
    require(paths == {p.relative_to(dataset / "vault").as_posix()
                      for p in (dataset / "vault").rglob("*.md")}, "Inventory paths differ")
    require(manifest["schemas"]["native"] >= 10_000, "Too few native WorkItems")
    return by_id


def scratch_env(home):
    return {
        **os.environ, "HOME": str(home), "USERPROFILE": str(home),
        "XDG_CONFIG_HOME": str(home / "config"), "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"), "XDG_CACHE_HOME": str(home / "cache"),
    }


class Evidence:
    def __init__(self, directory):
        self.directory = directory
        self.log = directory / "commands.log"

    def record(self, text):
        with self.log.open("a", encoding="utf-8") as handle:
            handle.write(text + "\n")
        print(text, flush=True)

    def cli(self, label, binary, vault, home, *args, exit_code=0, input_path=None):
        command = [str(binary), "--vault", str(vault), "--timezone", TIMEZONE, *args]
        input_path = input_path or Path(os.devnull)
        redirect = shlex.quote(str(input_path))
        self.record(f"{label} $ HOME={shlex.quote(str(home))} {shlex.join(command)} < {redirect}")
        output = self.directory / f"{label}.out"
        errors = self.directory / f"{label}.err"
        with input_path.open("rb") as stdin, output.open("wb") as stdout, errors.open("wb") as stderr:
            result = subprocess.run(command, env=scratch_env(home), stdin=stdin,
                                    stdout=stdout, stderr=stderr, timeout=90)
        self.record(f"{label} exit={result.returncode} expected={exit_code}")
        require(result.returncode == exit_code, f"{label} see {label}.err")
        if not exit_code:
            require(errors.stat().st_size == 0, f"{label} stderr not empty")
        return output


def verify_projection(export, rows, vault, *, detail):
    exact_ids(export, rows.keys())
    for output in export:
        uid = output["id"]
        expected = rows[uid]
        fields = expected["fields"]
        item = output["work_item"]
        for field in ("title", "project_id", "depth", "revision"):
            require(output[field] == expected[field], f"{uid}: {field} mismatch")
        require(Path(output["source_path"]) == vault / expected["path"], f"{uid}: source path")
        require(item["source"] == expected["source"], f"{uid}: schema source")
        require(item["status"] == fields.get("status", "todo"), f"{uid}: status")
        require(item["parent_id"] == fields.get("parent_id", fields.get("parent_task_id")),
                f"{uid}: parent")
        if expected["source"] == "native":
            incomplete = sorted(dependency for dependency in fields.get("depends_on", [])
                                if rows[dependency]["fields"]["status"] != "completed")
            if fields["status"] in {"completed", "cancelled", "archived"}:
                readiness = {"kind": "not_applicable"}
            elif incomplete:
                readiness = {"kind": "blocked", "prerequisite_ids": incomplete}
            else:
                readiness = {"kind": "ready"}
            require(item["readiness"] == readiness, f"{uid}: readiness")
            require(output["blocked"] == (readiness["kind"] == "blocked"), f"{uid}: blocked")
            if not detail:
                for field in ("estimated_minutes", "planned_time"):
                    require(item.get(field) == fields.get(field), f"{uid}: baseline {field}")
        if detail:
            for field in DETAIL_FIELDS:
                default = [] if field in {"time_blocks", "depends_on", "evidence"} else None
                require(item.get(field, default) == fields.get(field, default), f"{uid}: {field}")
                if expected["source"] == "native":
                    require(item["field_capabilities"][field]["availability"]
                            == ("present" if field in fields else "default"),
                            f"{uid}: {field} capability")


def verify_calendar(path, selectors, day, titles):
    anchor, child = selectors["anchor_id"], selectors["child_id"]
    # The occurrence start distinguishes reservations with the same document UUID.
    if day == "2027-01-31":
        expected = [
            (anchor, "active_period", False, "2027-01-31"),
            (anchor, "time_block", True, "2027-01-31T20:00:00+08:00"),
            (anchor, "time_block", True, "2027-01-31T23:30:00+08:00"),
        ]
    else:
        expected = [
            (anchor, "active_period", False, "2027-01-31"),
            (anchor, "deadline", False, "2027-02-01"),
            (anchor, "time_block", True, "2027-01-31T23:30:00+08:00"),
            (anchor, "time_block", False, "2027-02-01T08:00:00+08:00"),
            (child, "time_block", True, "2027-02-01T09:00:00+08:00"),
            (child, "time_block", True, "2027-02-01T11:00:00+08:00"),
        ]
    actual = []
    for row in json.loads(path.read_bytes()):
        uid, occurrence = row["id"], row["occurrence"]
        require(row["title"] == titles[uid], f"{day}: calendar title {uid}")
        if occurrence.get("start") == "2027-01-31T23:30:00+08:00":
            require(occurrence["end"] == "2027-02-01T00:30:00+08:00", "Cross-month endpoint")
        actual.append((uid, row["kind"], row["busy"], occurrence.get("start", occurrence.get("value"))))
    require(Counter(actual) == Counter(expected), f"{day}: calendar occurrence set {actual}")
    return len(actual)


def verify_projects(evidence, binary, vault, home, rows):
    request = evidence.directory / "projects-request.jsonl"
    request.write_text(json_line({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "list_projects", "arguments": {}, "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        }},
    }) + "\n", encoding="ascii")
    response, = json_lines(evidence.cli(
        "candidate-projects", binary, vault, home, "mcp", "serve", input_path=request,
    ))
    require(response["id"] == 1, "Unexpected project tool response")
    projects = response["result"]["structuredContent"]["projects"]
    expected = {uid: row for uid, row in rows.items() if row["source"] == "project"}
    exact_ids(projects, expected.keys())
    for project in projects:
        for field in ("title", "revision"):
            require(project[field] == expected[project["id"]][field], f"Project {field} mismatch")
    return projects


def make_baseline_vault(vault, destination, rows):
    shutil.copytree(vault, destination)
    compatible = {}
    for uid, row in rows.items():
        if row["source"] == "native" and ADDED_FIELDS & row["fields"].keys():
            path = destination / row["path"]
            document = path.read_bytes()
            lines = document.splitlines(keepends=True)
            fields_end = lines.index(b"---\n", 1)
            keep = [line for line in lines[1:fields_end]
                    if line.split(b":", 1)[0].decode("ascii") not in ADDED_FIELDS]
            document = b"".join([lines[0], *keep, *lines[fields_end:]])
            path.write_bytes(document)
            row = {**row, "revision": sha256(document).hexdigest(),
                   "fields": {key: value for key, value in row["fields"].items()
                              if key not in ADDED_FIELDS}}
        compatible[uid] = row
    return compatible


def verify_pty(evidence, scratch, binary, vault, rows, selectors):
    home = scratch / "pty-home"
    home.mkdir(mode=0o700)
    tmux = ["tmux", "-S", str(scratch / "fixture.sock"), "-f", "/dev/null"]
    exit_path = scratch / "pty-exit.txt"
    command = shlex.join([str(binary), "--vault", str(vault), "--timezone", TIMEZONE,
                          "tui", "--date", "2027-01-31"])
    pane = "fixture:0.0"
    tmux_version = subprocess.check_output(["tmux", "-V"], text=True, timeout=10).strip()
    evidence.record(f"pty terminal={tmux_version} size=110x52")
    terminal_env = {**scratch_env(home), "SHELL": "/bin/sh"}

    def run(*args, check=True):
        return subprocess.run([*tmux, *args], env=terminal_env, check=check,
                              capture_output=True, text=True, timeout=10)

    def keys(text):
        evidence.record(f"pty send {text!r} + Enter")
        run("send-keys", "-t", pane, "-l", text)
        run("send-keys", "-t", pane, "Enter")

    def screen(label, predicate):
        deadline = time.monotonic() + 15
        path = evidence.directory / f"pty-{label}.txt"
        while time.monotonic() < deadline:
            captured = run("capture-pane", "-p", "-t", pane, check=False)
            path.write_text(captured.stdout + captured.stderr, encoding="utf-8")
            if captured.returncode == 0 and predicate(captured.stdout):
                evidence.record(f"pty-{label} assertions passed")
                return captured.stdout
            time.sleep(0.05)
        raise ValueError(f"PTY screen expectation not met: {path}")

    launch = [*tmux, "new-session", "-d", "-s", "fixture", "-x", "110", "-y", "52",
              f"{command}; printf '%s\\n' \"$?\" > {shlex.quote(str(exit_path))}"]
    evidence.record(f"pty $ HOME={shlex.quote(str(home))} {shlex.join(launch)}")
    subprocess.run(launch, env=terminal_env, check=True, timeout=10)
    try:
        screen("jan", lambda text: "Month  2027-01-31" in text and "2 busy ." in text)
        keys(":date 2027-02-01")
        screen("feb", lambda text: "Month  2027-02-01" in text and "3 busy !." in text)
        keys(f":search {selectors['text']}")
        rendered = screen("text", lambda text: f"›   {selectors['text_first']}" in text)
        rendered_titles = re.findall(r"nwb-needle-07 Root \d{4}", rendered)
        expected_titles = sorted(row["title"] for row in rows.values()
                                 if selectors["text"] in row["title"])
        require(rendered_titles == expected_titles, "PTY text hits or ordering")
        run("send-keys", "-t", pane, "Escape")
        keys(f":search {selectors['anchor_id']}")
        title = selectors["anchor_title"]
        screen("uuid", lambda text: "PICKER" in text and f"›   {title}" in text)
        run("send-keys", "-t", pane, "Enter")
        screen("outline", lambda text: "Outline  2027-02-01" in text
               and f"›   {title}  [todo]  45 min  01-31 23:30 → 02-01 00:30" in text)
        keys(":quit")
        deadline = time.monotonic() + 10
        while not exit_path.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
        status = exit_path.read_text().strip() if exit_path.exists() else "missing"
        evidence.record(f"pty binary exit={status} expected=0")
        require(status == "0", "PTY exit status")
    finally:
        run("kill-server", check=False)


def verify(args, scratch, evidence):
    fixed_manifest = json.loads(Path(__file__).with_name("manifest.json").read_bytes())
    datasets = [scratch / name for name in ["run-a", "run-b"]]
    for seed, dataset in enumerate(datasets, start=1):
        command = ["uv", "run", "--no-project", str(Path(__file__).with_name("generate.py")),
                   str(dataset)]
        evidence.record(f"{dataset.name} $ PYTHONHASHSEED={seed} {shlex.join(command)}")
        output = evidence.directory / f"{dataset.name}-generate.log"
        with output.open("wb") as log:
            result = subprocess.run(command, env={**os.environ, "PYTHONHASHSEED": str(seed)},
                                    stdout=log, stderr=subprocess.STDOUT, timeout=90)
        evidence.record(f"{dataset.name} generate exit={result.returncode} expected=0")
        require(result.returncode == 0, f"Generation failed, see {output}")
        manifest = json.loads((dataset / "manifest.json").read_bytes())
        require(manifest == fixed_manifest, f"Manifest drift: {dataset}")
        require(tree_digest(dataset / "vault") == manifest["normalized_tree_sha256"],
                f"Vault tree drift: {dataset}")
        rows = verify_inventory(dataset, manifest)
        evidence.record(f"{dataset.name} normalized SHA-256 {manifest['normalized_tree_sha256']}")
    require((datasets[0] / "inventory.jsonl").read_bytes()
            == (datasets[1] / "inventory.jsonl").read_bytes(), "Isolated inventories differ")
    shutil.copyfile(datasets[0] / "inventory.jsonl", evidence.directory / "inventory.jsonl")
    write_json(evidence.directory / "manifest.json", manifest)

    vault = datasets[0] / "vault"
    home = scratch / "home"
    home.mkdir(mode=0o700)
    items = {uid: row for uid, row in rows.items() if row["source"] != "project"}
    native = {uid: row for uid, row in items.items() if row["source"] == "native"}
    selectors = manifest["selectors"]

    def candidate(label, *arguments):
        return evidence.cli(f"candidate-{label}", args.candidate, vault, home, *arguments)

    require(candidate("validate", "validate").read_text().strip() == f"Vault is valid ({TIMEZONE})",
            "Validation message")
    native_export = json_lines(candidate("native", "vault", "list-work-items"))
    all_export = json_lines(candidate("all", "vault", "list-work-items", "--all-schemas"))
    verify_projection(all_export, items, vault, detail=True)
    exact_ids(native_export, native.keys())
    by_id = {row["id"]: row for row in all_export}
    require(all(row == by_id[row["id"]] for row in native_export), "Native and all-schema output drift")
    summaries = {
        name: {"count": len(export), "sha256": digest_lines(row["id"] for row in export)}
        for name, export in [("native", native_export), ("work_items", all_export)]
    }
    projects = verify_projects(evidence, args.candidate, vault, home, rows)
    summaries["all_documents"] = {
        "count": len(all_export) + len(projects),
        "sha256": digest_lines(row["id"] for row in [*all_export, *projects]),
    }
    for name, summary in summaries.items():
        require(summary == manifest["uuid_sets"][name], f"{name} UUID digest differs")
    scope_ids = defaultdict(list)
    for row in native_export:
        scope_ids[row["project_id"]].append(row["id"])
    summaries["scope_uuid_sha256"] = {}
    for scope, count in manifest["scopes"].items():
        ids = scope_ids[manifest["project_ids"].get(scope)]
        scope_hash = digest_lines(ids)
        require(len(ids) == count, f"{scope} export count")
        require(scope_hash == manifest["scope_uuid_sha256"][scope], f"{scope} UUID digest")
        summaries["scope_uuid_sha256"][scope] = scope_hash
    text_matches = [row["id"] for row in native_export if selectors["text"] in row["title"]]
    require(len(text_matches) == selectors["text_count"], "Text count")
    summaries["text"] = {"count": len(text_matches), "sha256": digest_lines(text_matches)}
    require(summaries["text"]["sha256"] == selectors["text_sha256"], "Text UUID digest")

    for name in ["anchor_id", "deep_id"]:
        uid = selectors[name]
        result = json_lines(candidate(name, "vault", "list-work-items", "--id", uid))
        require(result == [by_id[uid]], f"Exact-ID {uid} differs")
    uid = selectors["child_id"]
    recorded = json.loads(candidate("evidence", "vault", "work-item-evidence", "--id", uid).read_bytes())
    require(recorded == {"id": uid, "source": "native", "revision": items[uid]["revision"],
                         "workflow_revision": items[uid]["fields"]["workflow_revision"],
                         "evidence": items[uid]["fields"]["evidence"]}, "Recorded evidence")

    outline = candidate("outline", "outline").read_text().splitlines()
    expected_outline = Counter(
        "  " * row["depth"] + row["title"] + (" [blocked]" if by_id.get(uid, {}).get("blocked") else "")
        for uid, row in rows.items()
    )
    require(Counter(outline) == expected_outline, "Outline titles, blocked markers or depths")
    summaries["outline_rows"] = len(outline)
    summaries["calendar"] = {
        day: verify_calendar(candidate(f"calendar-{day}", "calendar", "--date", day, "--json"),
                             selectors, day, {uid: row["title"] for uid, row in rows.items()})
        for day in selectors["calendar_days"]
    }

    baseline_home = scratch / "baseline-home"
    baseline_home.mkdir(mode=0o700)
    denied = evidence.cli("baseline-full-schema", args.baseline, vault, baseline_home, "validate",
                          exit_code=1)
    require(not denied.read_bytes(), "Baseline unexpectedly emitted success output")
    rejection = (evidence.directory / "baseline-full-schema.err").read_text()
    require(re.search(r"unknown field [`'\"](?:active_period|deadline|time_blocks)", rejection),
            "Baseline did not reject the added native fields")
    compatible = scratch / "baseline-compatible"
    common_rows = make_baseline_vault(vault, compatible, items)
    compatible_hash = tree_digest(compatible)
    evidence.cli("baseline-compatible-validate", args.baseline, compatible, baseline_home, "validate")
    baseline_export = json_lines(evidence.cli(
        "baseline-compatible-all", args.baseline, compatible, baseline_home,
        "vault", "list-work-items", "--all-schemas",
    ))
    verify_projection(baseline_export, common_rows, compatible, detail=False)
    compatible_export = json_lines(evidence.cli(
        "candidate-compatible-all", args.candidate, compatible, home,
        "vault", "list-work-items", "--all-schemas",
    ))
    verify_projection(compatible_export, common_rows, compatible, detail=True)
    require(tree_digest(compatible) == compatible_hash, "Compatible Vault changed after reads")
    summaries["baseline_compatible"] = {
        "count": len(baseline_export), "sha256": digest_lines(row["id"] for row in baseline_export),
        "normalized_tree_sha256": compatible_hash,
    }
    if args.pty:
        verify_pty(evidence, scratch, args.candidate, vault, rows, selectors)
    require(all(tree_digest(dataset / "vault") == manifest["normalized_tree_sha256"]
                for dataset in datasets), "Fixture bytes changed after reads")
    write_json(evidence.directory / "result.json", summaries)
    evidence.record(f"verification passed {json_line(summaries)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--baseline", required=True, type=Path)
    parser.add_argument("--evidence", required=True, type=Path, help="new directory for read evidence")
    parser.add_argument("--pty", action="store_true", help="also verify Linux PTY frames using tmux")
    args = parser.parse_args()
    args.candidate = args.candidate.resolve(strict=True)
    args.baseline = args.baseline.resolve(strict=True)
    require(sha256(args.candidate.read_bytes()).digest() != sha256(args.baseline.read_bytes()).digest(),
            "Candidate and baseline binaries are byte-identical")
    args.evidence = args.evidence.resolve()
    args.evidence.mkdir()
    evidence = Evidence(args.evidence)
    evidence.record(f"Python {sys.version.split()[0]}")
    with TemporaryDirectory(prefix="mcbtodo-native-fixture.") as temporary:
        verify(args, Path(temporary).resolve(), evidence)
