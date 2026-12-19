# mcbtodo projection v1 consistency vectors

Each subdirectory is a complete snapshot directory with `manifest.json` and
`records.ndjson`. Vectors are validated against
`../schema/manifest-v1.schema.json` and `../schema/record-v1.schema.json`
plus the contract rules in `../mcbtodo-projection-v1.md`.

## Valid

| Directory | Expected result |
| --- | --- |
| `valid/complete-snapshot` | Canonical example exported from `tests/fixtures/projection-vault` |
| `valid/empty-snapshot` | Valid; zero records and zero-byte `records.ndjson` |

## Invalid

| Directory | Expected diagnostic |
| --- | --- |
| `invalid/duplicate_uuid` | `duplicate_external_id` |
| `invalid/dangling_ref` | `dangling_ref` |
| `invalid/unsupported_contract_version` | `unsupported_contract_version` |
| `invalid/snapshot_digest_mismatch` | `snapshot_digest_mismatch` |
| `invalid/unknown_kind` | `unsupported_kind` |

All invalid snapshots other than `snapshot_digest_mismatch` carry a correctly
computed `snapshot_id` so validation reaches the intended contract rule.
