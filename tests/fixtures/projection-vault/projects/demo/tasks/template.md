---
schema: mcbtodo.task/v1
id: 02051d37-d7d9-4331-88f5-ce38a1a36f05
project_id: 10000000-0000-4000-8000-000000000001
status: todo
priority: high
active_period:
  kind: date_time_span
  start: "2026-11-21T09:00:00+00:00"
  end: "2026-11-21T10:00:00+00:00"
  timezone: UTC
deadline:
  kind: date_time
  value: "2026-11-21T18:00:00+00:00"
  timezone: UTC
recurrence:
  start: "2026-11-21"
  through: "2026-11-28"
  frequency: weekly
  interval: 1
  dst:
    gap: skip
    fold: earlier
tags: [weekly]
---

# Weekly Review Template

Recurrence rules are not expanded by the exporter.
