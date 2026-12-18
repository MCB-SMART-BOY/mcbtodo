"""Generate the deterministic mcbtodo Phase 0 Vault and expected query results."""

import argparse
from collections import Counter, defaultdict
from datetime import date, timedelta
from hashlib import sha256
import json
from pathlib import Path
from uuid import UUID, uuid5

NAMESPACE = UUID("7c61be9e-0f03-4a98-a418-05ab7dea7240")
BASE = date(2020, 1, 1)
CHECK_DAY = date(2022, 6, 15)
STOPICS = "delivery support research operations platform docs migration quality".split()
AREAS = "north south east west central global".split()
PROJECT_STATES = {0: "planned", 1: "active", 2: "active", 3: "active", 4: "active",
                  5: "completed", 6: "completed", 7: "completed", 8: "archived", 9: "cancelled"}


def uuid(kind, index, unit=None):
    name = f"{kind}:{index:05d}" + (f":{unit}" if unit is not None else "")
    return str(uuid5(NAMESPACE, name))


def task_state(n):
    if n < 56:
        return "completed"
    if n < 70:
        return "archived"
    if n < 82:
        return "todo"
    if n < 92:
        return "in_progress"
    if n < 97:
        return "waiting_review"
    return "cancelled"


def unit_state(parent_state, n):
    if parent_state in ("completed", "archived"):
        return "completed"
    if parent_state == "cancelled":
        return "completed" if n < 25 else "cancelled"
    if n < 30:
        return "completed"
    if n < 43:
        return "in_progress"
    if n < 49:
        return "waiting_review"
    return "todo"


def priority(n):
    return ("urgent" if n < 5 else "high" if n < 25 else "normal" if n < 80 else "low")


def array(values):
    return "[" + ", ".join(values) + "]"


def active(start, through):
    return f"active_period: {{kind: date_span, start: {start}, through: {through}}}"


def due(day, precise):
    if precise:
        return f'deadline: {{kind: date_time, value: "{day}T17:00:00+08:00", timezone: Asia/Shanghai}}'
    return f"deadline: {{kind: date, value: {day}}}"


def date_for(n, multiplier):
    return BASE + timedelta(days=(n * multiplier) % 1750)


class Fixture:
    def __init__(self, root):
        self.root = root
        self.ids = set()
        self.hashes = {}
        self.counts = defaultdict(Counter)
        self.expected_outline = []
        self.edges = []
        self.calendar = []

    def write(self, relative, schema, identifier, title, fields, body):
        assert identifier not in self.ids and UUID(identifier).version == 5
        self.ids.add(identifier)
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        data = "\n".join(
            ["---", f"schema: mcbtodo.{schema}/v1", f"id: {identifier}", *fields, "---",
             "", f"# {title}", "", body, ""]
        ).encode()
        with path.open("xb") as file:
            file.write(data)
        self.hashes[relative] = sha256(data).hexdigest()
        self.counts["documents"][schema] += 1

    def tags(self, kind, n, area=None):
        tags = [STOPICS[n % len(STOPICS)]]
        if n % 4 != 1:
            tags.append(area or AREAS[(n // 7) % len(AREAS)])
        if n % 13 == 0:
            tags.append("retrospective")
        if n % 19 == 0:
            tags.append("handover")
        self.counts[f"{kind}_tags"].update(tags)
        self.counts[f"{kind}_tag_count"][len(tags)] += 1
        return f"tags: {array(tags)}"

    def expect_calendar(self, identifier, title, kind, start, end, busy=False):
        if start <= CHECK_DAY <= end:
            self.calendar.append((identifier, title, kind, busy))

    def audit_disk(self, evidence):
        paths = sorted(p for p in self.root.rglob("*") if p.is_file())
        assert len(paths) == len(self.hashes)
        manifest = []
        total_bytes = 0
        file_allocated_bytes = 0
        size_by_type = Counter()
        for path in paths:
            data = path.read_bytes()
            digest = sha256(data).hexdigest()
            relative = path.relative_to(self.root).as_posix()
            assert self.hashes[relative] == digest
            manifest.append(f"{digest}  {relative}\n")
            total_bytes += len(data)
            file_allocated_bytes += path.stat().st_blocks * 512
            size_by_type[data.split(b"\n", 2)[1].decode().removeprefix("schema: ")] += len(data)
        manifest_bytes = "".join(manifest).encode()
        (evidence / "vault.sha256").write_bytes(manifest_bytes)
        return {
            "files": len(paths), "unique_ids": len(self.ids),
            "directories_excluding_root": sum(p.is_dir() for p in self.root.rglob("*")),
            "logical_file_bytes": total_bytes, "st_blocks_file_bytes_at_generation": file_allocated_bytes,
            "logical_bytes_by_schema": dict(size_by_type),
            "sha256_of_sorted_relative_path_manifest": sha256(manifest_bytes).hexdigest(),
        }


def create_projects(fixture):
    outline = {}
    task_index = 0
    for project_index in range(125):
        project_id = uuid("project", project_index)
        project_title = f"Phase 0 Project {project_index:03d}"
        project_dir = f"projects/project-{project_index:03d}"
        area = AREAS[project_index % len(AREAS)]
        project_state = PROJECT_STATES[(project_index * 3) % 10]
        fields = [f"status: {project_state}", fixture.tags("project", project_index, area)]
        project_start = date_for(project_index, 97)
        if project_index % 5 != 3:
            project_end = project_start + timedelta(days=45 + project_index % 60)
            fields.append(active(project_start, project_end))
            fixture.counts["plans"]["project_active_period"] += 1
            fixture.expect_calendar(project_id, project_title, "active_period", project_start, project_end)
        if project_index % 3 == 0:
            project_due = project_start + timedelta(days=120)
            precise = project_index % 4 == 0
            fields.append(due(project_due, precise))
            fixture.counts["plans"][f"project_deadline_{'date_time' if precise else 'date'}"] += 1
            fixture.expect_calendar(project_id, project_title, "deadline", project_due, project_due)
        task_count = (40, 60, 80, 100, 120)[project_index % 5]
        fixture.counts["tasks_per_project"][task_count] += 1
        fixture.counts["project_status"][project_state] += 1
        fixture.write(f"{project_dir}/project.md", "project", project_id, project_title, fields,
                      f"Historical records for the {area} team. The record covers {task_count} tasks.")

        project_tasks = {}
        project_units = []
        for within_project in range(task_count):
            n = task_index
            task_index += 1
            task_id = uuid("task", n)
            title = f"Phase 0 Task {n:05d}"
            status = task_state((n * 43 + 7) % 100)
            task_priority = priority((n * 73 + 17) % 100)
            fields = [f"project_id: {project_id}", f"status: {status}",
                      f"priority: {task_priority}", fixture.tags("task", n, area)]
            opened = date_for(n, 137)
            if n % 5 < 2:
                end = opened + timedelta(days=3 + n % 24)
                fields.append(active(opened, end))
                fixture.counts["plans"]["task_active_period"] += 1
                fixture.expect_calendar(task_id, title, "active_period", opened, end)
            if n % 7 < 4:
                until = opened + timedelta(days=7 + n % 24)
                precise = n % 11 < 2
                fields.append(due(until, precise))
                fixture.counts["plans"][f"task_deadline_{'date_time' if precise else 'date'}"] += 1
                fixture.expect_calendar(task_id, title, "deadline", until, until)
            fixture.counts["task_opened_year"][opened.year] += 1
            fixture.counts["task_status"][status] += 1
            fixture.counts["task_priority"][task_priority] += 1
            body = f"Historical record opened {opened} for the {area} team.\n"
            body += "\n".join(
                f"- Review {STOPICS[(n + k) % len(STOPICS)]} notes and update the handover."
                for k in range(1 + n % 8)
            )
            fixture.write(f"{project_dir}/tasks/task-{n:05d}.md", "task", task_id, title, fields, body)

            bucket = (n * 67 + 11) % 100
            unit_count = 1 if bucket < 20 else 2 if bucket < 65 else 3 if bucket < 90 else 4
            fixture.counts["units_per_task"][unit_count] += 1
            task_units = {}
            for slot in range(unit_count):
                unit_id = uuid("unit", n, slot)
                unit_title = f"Phase 0 WorkUnit {n:05d}-{slot}"
                state = unit_state(status, (n * 23 + slot * 19) % 100)
                unit_priority = priority((n * 47 + slot * 29) % 100)
                unit_fields = [f"project_id: {project_id}", f"parent_task_id: {task_id}",
                               f"status: {state}", f"priority: {unit_priority}",
                               fixture.tags("work_unit", n + 31 * slot, area)]
                parents = {}
                if slot > 0 and (n + slot) % 5 != 0:
                    prior = project_units[-1]
                    parents[prior[0]] = (prior[2], "same_task")
                if slot > 1 and (n + slot) % 3 == 0:
                    prior = project_units[-slot]
                    parents[prior[0]] = (prior[2], "same_task")
                if within_project > 0 and (n * 5 + slot * 3) % 16 < 5:
                    previous_tasks = [u for u in project_units[-14:] if u[1] != n]
                    prior = previous_tasks[-1 - ((n + slot) % min(3, len(previous_tasks)))]
                    parents[prior[0]] = (prior[2], "cross_task")
                if parents:
                    unit_fields.append(f"depends_on: {array(sorted(parents))}")
                for parent, (_, edge_kind) in parents.items():
                    fixture.edges.append((parent, unit_id))
                    fixture.counts["edge_type"][edge_kind] += 1
                fixture.counts["unit_indegree"][len(parents)] += 1
                blocked = any(parent_state != "completed" for parent_state, _ in parents.values())
                fixture.counts["unit_blocked"][str(blocked).lower()] += 1
                fixture.counts["work_unit_status"][state] += 1
                fixture.counts["work_unit_priority"][unit_priority] += 1
                k = n * 7 + slot * 11
                if k % 8:
                    estimate = (15, 25, 45, 60, 90, 120, 180)[k % 7]
                    unit_fields.append(f"estimated_minutes: {estimate}")
                    fixture.counts["estimated_minutes"][estimate] += 1
                if k % 9 < 3:
                    until = opened + timedelta(days=5 + slot)
                    precise = k % 10 == 0
                    unit_fields.append(due(until, precise))
                    fixture.counts["plans"][f"work_unit_deadline_{'date_time' if precise else 'date'}"] += 1
                    fixture.expect_calendar(unit_id, unit_title, "deadline", until, until)
                if k % 8 < 2:
                    when = opened + timedelta(days=slot + 1)
                    hour = 8 + k % 9
                    busy = k % 5 != 0
                    unit_fields.extend(["time_blocks:", "  - when:",
                                        f'      start: "{when}T{hour:02d}:00:00+08:00"',
                                        f'      end: "{when}T{hour:02d}:45:00+08:00"',
                                        "      timezone: Asia/Shanghai",
                                        f"    availability: {'busy' if busy else 'free'}"])
                    fixture.counts["plans"][f"work_unit_time_block_{'busy' if busy else 'free'}"] += 1
                    fixture.expect_calendar(unit_id, unit_title, "time_block", when, when, busy)
                fixture.write(f"{project_dir}/units/unit-{n:05d}-{slot}.md", "work-unit", unit_id,
                              unit_title, unit_fields,
                              f"Record step {slot + 1} from the {opened.year} historical work log.")
                task_units[unit_id] = unit_title + (" [blocked]" if blocked else "")
                project_units.append((unit_id, n, state))
            project_tasks[task_id] = (title, task_units)
        outline[project_id] = (project_title, project_tasks)
    assert task_index == 10_000
    for _, (title, tasks) in sorted(outline.items()):
        fixture.expected_outline.append(title)
        for _, (task_title, units) in sorted(tasks.items()):
            fixture.expected_outline.append("  " + task_title)
            fixture.expected_outline.extend("    " + unit_title for _, unit_title in sorted(units.items()))
    return [unit_id for _, tasks in outline.values() for _, units in tasks.values() for unit_id in units]


def create_calendar(fixture):
    for n in range(840):
        event_id = uuid("event", n)
        event_title = f"Phase 0 Calendar Event {n:04d}"
        day = date_for(n, 271)
        if n % 13 == 0:
            day = CHECK_DAY
        busy = n % 7 < 5
        if n % 5 < 2:
            end = day + timedelta(days=n % 3)
            when = f"when: {{kind: date_span, start: {day}, through: {end}}}"
            kind = "date_span"
        else:
            end = day
            zone, offset = ("Asia/Tokyo", "+09:00") if n % 4 == 1 else ("Asia/Shanghai", "+08:00")
            hour = 9 + n % 8
            when = (f'when: {{kind: date_time_span, start: "{day}T{hour:02d}:00:00{offset}", '
                    f'end: "{day}T{hour:02d}:50:00{offset}", timezone: {zone}}}')
            kind = f"date_time_span_{zone}"
        fixture.counts["calendar_distribution"][f"{kind}_{'busy' if busy else 'free'}"] += 1
        fixture.expect_calendar(event_id, event_title, "event", day, end, busy)
        fixture.write(f"calendar/event-{n:04d}.md", "calendar-event", event_id, event_title,
                      [when, f"availability: {'busy' if busy else 'free'}", fixture.tags("event", n)],
                      f"Historical calendar entry from {day.year} for {STOPICS[n % len(STOPICS)]}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("vault", type=Path)
    parser.add_argument("evidence", type=Path)
    args = parser.parse_args()
    args.vault.mkdir()
    args.evidence.mkdir()
    fixture = Fixture(args.vault)
    units = create_projects(fixture)
    create_calendar(fixture)
    disk = fixture.audit_disk(args.evidence)
    assert fixture.counts["documents"] == {
        "project": 125, "task": 10_000, "work-unit": 22_500, "calendar-event": 840,
    }
    assert len(fixture.expected_outline) == 32_625 and fixture.counts["unit_blocked"]["true"] > 0
    (args.evidence / "fixture.json").write_text(json.dumps({
        "namespace": str(NAMESPACE), "rule": "UUIDv5 namespace above, UTF-8 names project:00000, "
                                           "task:00000, unit:00000:0, event:00000 (zero-based)",
        "disk": disk, "counts": fixture.counts,
        "graph_edges": len(fixture.edges), "calendar_check_day": str(CHECK_DAY),
        "calendar_check_kinds": Counter(kind for _, _, kind, _ in fixture.calendar),
    }, indent=2, sort_keys=True) + "\n")
    (args.evidence / "expected-outline.txt").write_text("\n".join(fixture.expected_outline) + "\n")
    (args.evidence / "expected-graph.json").write_text(json.dumps({
        "nodes": sorted(units), "edges": sorted(fixture.edges),
    }) + "\n")
    (args.evidence / "expected-calendar.json").write_text(json.dumps(sorted(fixture.calendar)) + "\n")
    print(f"Verified {disk['files']} documents by disk readback, {disk['logical_file_bytes']} logical bytes.")


if __name__ == "__main__":
    main()
