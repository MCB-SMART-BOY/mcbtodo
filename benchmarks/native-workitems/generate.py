"""Generate the fixed §18 WorkItem fixture in a new, disposable directory."""

import argparse
from collections import Counter
from datetime import date, timedelta
from hashlib import sha256
import json
from pathlib import Path
from uuid import UUID, uuid5


SEED = "mcbtodo-section18-native-workitems-v1"
NAMESPACE = UUID("6ba7b811-9dad-11d1-80b4-00c04fd430c8")  # DNS UUID namespace
GROUPS = 2560
ANCHOR = 6
TIMEZONE = "Asia/Shanghai"
PROJECTS = ("Harbor", "Orchard", "Mesa", "Grove", "Legacy")
SCOPE_BUCKETS = ["Standalone"] * 4 + ["Harbor"] * 8 + ["Orchard"] * 4 + ["Mesa"] * 3 + ["Grove"]
STATUSES = ("todo", "in_progress", "waiting_review", "completed", "cancelled", "archived")
KINDS = {"native": "work-item/v2", "legacy_task": "task/v1",
         "legacy_work_unit": "work-unit/v1", "project": "project/v1"}


def fixture_id(label):
    return str(uuid5(NAMESPACE, f"{SEED}:{label}"))


def work_id(group, depth):
    return fixture_id(f"work:{group}:{depth}")


def json_line(value):
    return json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":"))


def write_json(path, value):
    path.write_text(json.dumps(value, sort_keys=True, indent=2) + "\n", encoding="ascii")


def digest_lines(lines):
    return sha256("".join(f"{line}\n" for line in sorted(lines)).encode("ascii")).hexdigest()


def tree_digest(vault):
    records = []
    for path in vault.rglob("*"):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise ValueError(f"Unexpected Vault entry: {path}")
        if path.is_file():
            relative = path.relative_to(vault).as_posix()
            records.append(f"{relative}\t{sha256(path.read_bytes()).hexdigest()}")
    return digest_lines(records)


def span(day, start, end, end_day=None):
    return {
        "start": f"{day}T{start}:00+08:00",
        "end": f"{end_day or day}T{end}:00+08:00",
        "timezone": TIMEZONE,
    }


def work_fields(group, depth, project_id):
    work_item_id = work_id(group, depth)
    fields = {
        "id": work_item_id,
        "status": STATUSES[(group + depth) % len(STATUSES)],
        "priority": ("low", "normal", "high")[int(UUID(work_item_id)) % 3],
        "tags": ["fixture", f"depth-{depth}"],
    }
    if depth:
        fields["parent_id"] = work_id(group, depth - 1)
        fields["depends_on"] = [work_id(group, depth - 1)]
        if depth == 3 and group % 4 == 0:
            fields["depends_on"].append(work_id(group, 0))
    elif project_id:
        fields["project_id"] = project_id

    if (group + depth) % 3 != 0:
        fields["estimated_minutes"] = 15 + int(UUID(work_item_id)) % 166
    if group == ANCHOR and depth <= 1:
        jan, feb = "2027-01-31", "2027-02-01"
        if depth == 0:
            fields.update(
                estimated_minutes=45,
                planned_time=span(jan, "23:30", "00:30", feb),
                active_period={"kind": "date_span", "start": jan, "through": "2027-02-02"},
                deadline={"kind": "date", "value": feb},
                time_blocks=[
                    {"when": span(jan, "20:00", "20:30"), "availability": "busy"},
                    {"when": span(feb, "08:00", "08:30"), "availability": "free"},
                ],
            )
        else:
            fields.update(
                planned_time=span(feb, "09:00", "10:00"),
                time_blocks=[{"when": span(feb, "11:00", "12:00"), "availability": "busy"}],
                workflow_revision=sha256(SEED.encode("ascii")).hexdigest(),
                evidence=[{"run_id": fixture_id("recorded-run"), "step_index": 3}],
            )
    elif group % 7 == 0:
        day = date(2027, 2 + (group // 7) % 3, 3 + (group // 21) % 24)
        if depth == 0:
            fields["active_period"] = {
                "kind": "date_span", "start": day.isoformat(),
                "through": (day + timedelta(days=2)).isoformat(),
            }
            fields["deadline"] = {"kind": "date", "value": day.isoformat()}
        if depth <= 1:
            fields["planned_time"] = span(day, "09:00", "10:00")
            fields["time_blocks"] = [
                {"when": span(day, "14:00", "15:00"),
                 "availability": "busy" if depth == 0 else "free"},
            ]
    return fields


def generate(destination):
    destination.mkdir()
    vault = destination / "vault"
    rows = []

    def write(kind, title, relative, fields, project_id=None, depth=0, **extra):
        path = vault / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        front_matter = [f"schema: mcbtodo.{KINDS[kind]}"]
        front_matter.extend(f"{key}: {json_line(value)}" for key, value in fields.items())
        document = "\n".join([
            "---", *front_matter, "---", "", f"# {title}", "",
            "Synthetic §18 performance fixture.", "",
        ]).encode("utf-8")
        path.write_bytes(document)
        rows.append({
            "id": fields["id"], "source": kind, "title": title, "path": relative,
            "revision": sha256(document).hexdigest(), "fields": fields,
            "project_id": project_id, "depth": depth, **extra,
        })

    project_ids = {name: fixture_id(f"project:{name}") for name in PROJECTS}
    for name, uid in project_ids.items():
        write("project", f"Fixture {name} Project", f"projects/{name.lower()}/project.md",
              {"id": uid}, uid)

    legacy_ids = {}
    for index in range(2):
        project_id = project_ids["Legacy"]
        task_id = fixture_id(f"legacy-task:{index}")
        unit_id = fixture_id(f"legacy-unit:{index}")
        legacy_ids[f"task_{index}"] = task_id
        legacy_ids[f"unit_{index}"] = unit_id
        write("legacy_task", f"Legacy Task {index}", f"projects/legacy/tasks/{task_id}.md",
              {"id": task_id, "project_id": project_id, "status": "todo",
               "deadline": {"kind": "date", "value": "2027-04-01"}}, project_id, 1)
        write("legacy_work_unit", f"Legacy Unit {index}", f"projects/legacy/units/{unit_id}.md",
              {"id": unit_id, "project_id": project_id, "parent_task_id": task_id,
               "estimated_minutes": 0 if index == 0 else 45}, project_id, 2)

    for group in range(GROUPS):
        project = SCOPE_BUCKETS[group % len(SCOPE_BUCKETS)]
        project_id = project_ids.get(project)
        for depth in range(4):
            fields = work_fields(group, depth, project_id)
            if depth > 0:
                title = f"Fixture Descendant {group:04}.{depth}"
            elif group == ANCHOR:
                title = f"Fixture Focus Anchor {group:04}"
            else:
                title = f"nwb-needle-{group % 64:02} Root {group:04}"
            write("native", title, f"work-items/{fields['id']}.md", fields,
                  project_id, depth + bool(project_id), group=group,
                  native_depth=depth, scope=project)

    rows.sort(key=lambda row: row["id"])
    (destination / "inventory.jsonl").write_text(
        "".join(json_line(row) + "\n" for row in rows), encoding="ascii",
    )
    native = [row for row in rows if row["source"] == "native"]
    work_items = [row for row in rows if row["source"] != "project"]
    text_matches = [row["id"] for row in native if "nwb-needle-07" in row["title"]]
    manifest = {
        "format": 1,
        "seed": SEED,
        "timezone": TIMEZONE,
        "root_groups": GROUPS,
        "normalized_tree_sha256": tree_digest(vault),
        "inventory_sha256": sha256((destination / "inventory.jsonl").read_bytes()).hexdigest(),
        "uuid_sets": {
            name: {"count": len(group), "sha256": digest_lines(row["id"] for row in group)}
            for name, group in [("all_documents", rows), ("work_items", work_items), ("native", native)]
        },
        "schemas": dict(Counter(row["source"] for row in rows)),
        "scopes": dict(Counter(row["scope"] for row in native)),
        "scope_uuid_sha256": {
            scope: digest_lines(row["id"] for row in native if row["scope"] == scope)
            for scope in sorted(set(SCOPE_BUCKETS))
        },
        "native_depths": dict(Counter(str(row["native_depth"]) for row in native)),
        "statuses": dict(Counter(row["fields"]["status"] for row in native)),
        "native_fields": {
            name: sum(name in row["fields"] for row in native)
            for name in ("depends_on", "estimated_minutes", "planned_time", "active_period",
                         "deadline", "time_blocks", "evidence")
        },
        "dependency_edges": sum(len(row["fields"].get("depends_on", [])) for row in native),
        "explicit_time_blocks": sum(len(row["fields"].get("time_blocks", [])) for row in native),
        "project_ids": project_ids,
        "legacy_ids": legacy_ids,
        "selectors": {
            "text": "nwb-needle-07",
            "text_count": len(text_matches),
            "text_sha256": digest_lines(text_matches),
            "text_first": "nwb-needle-07 Root 0007",
            "anchor_title": f"Fixture Focus Anchor {ANCHOR:04}",
            "anchor_id": work_id(ANCHOR, 0),
            "child_id": work_id(ANCHOR, 1),
            "deep_id": work_id(ANCHOR, 3),
            "calendar_days": ["2027-01-31", "2027-02-01"],
        },
    }
    write_json(destination / "manifest.json", manifest)
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="new directory for vault, inventory and manifest")
    print(json_line(generate(parser.parse_args().destination)))
