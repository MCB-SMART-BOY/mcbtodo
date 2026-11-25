---
schema: mcbtodo.work-unit/v1
id: 30000000-0000-4000-8000-000000000004
project_id: 10000000-0000-4000-8000-000000000001
parent_task_id: 20000000-0000-4000-8000-000000000002
status: todo
priority: low
estimated_minutes: 45
depends_on: [30000000-0000-4000-8000-000000000001]
deadline: {kind: date, value: "2026-11-24"}
time_blocks:
  - when:
      start: "2026-11-20T13:00:00+08:00"
      end: "2026-11-20T13:45:00+08:00"
      timezone: Asia/Shanghai
tags: [migration, estimate]
---

# Check stored fields

This WorkUnit points to a legacy prerequisite outside its own Task.
