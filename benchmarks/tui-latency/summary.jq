def dist:
    sort | length as $n |
    if $n == 0 then null else
        {
            min_ms: (.[0] / 1e6),
            median_ms: ((.[(($n - 1) / 2 | floor)] + .[($n / 2 | floor)]) / 2e6),
            p95_ms: (.[($n * 0.95 | ceil) - 1] / 1e6),
            max_ms: (.[-1] / 1e6)
        }
    end;

def counts_by(f):
    group_by(f) | map({key: (first | f | tostring), value: length}) | from_entries;

map(select(.warmup == false))
| group_by([.view, .condition, .operation, .columns, .rows])
| map(
    . as $samples
    | map(select(.status == "ok"
        and (.condition != "outline_pending"
             or (.upstream_ready_before == false and .upstream_ready_after == false)))) as $included
    | ($samples[0] | {view, condition, operation, columns, rows})
    + {
        attempted: ($samples | length),
        outcomes: ($samples | counts_by(.status)),
        eligible: ($included | length),
        upstream_readable: ($samples | map(select(.upstream_ready_before == true or .upstream_ready_after == true)) | length),
        load1_min: ($samples | map(.load1) | min),
        load1_max: ($samples | map(.load1) | max),
        total: ($included | map(.elapsed_ns // .total_ns) | dist),
        projection: ($included | map(.projection_ns // empty) | dist),
        draw: ($included | map(.draw_ns // empty) | dist),
        model_drop: ($included | map(.model_drop_ns // empty) | dist)
    }
)
