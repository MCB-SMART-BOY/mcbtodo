import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const fixture = JSON.parse(readFileSync(join(import.meta.dir, "case.json"), "utf8"));
const targetPath = "work-items/analysis.md";
const targetRevision = createHash("sha256")
  .update(readFileSync(join(import.meta.dir, "vault", targetPath))).digest("hex");
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const key = [fixture.workspaceId, fixture.scheduleId, fixture.localDate];

function unchanged({ before, after }) {
  assert(Array.isArray(before) && before.length > 0, "missing input Vault byte manifest");
  assert.deepEqual(after, before);
}

function proposal(rows, id, blockId, status) {
  assert.equal(rows.length, 1);
  assert.deepEqual(rows[0], {
    id, key, status, targetId: fixture.targetId, targetRevision, blockId, slot: fixture.slot,
  });
}

// A downstream adapter captures actual observations from the candidate. Each
// scenario starts in a fresh workspace and retains its own process/CLI trace.
export function acceptCandidate(observed) {
  const verify = (step, check) => {
    try {
      check();
      console.log(`PASS candidate step ${step}`);
    } catch (cause) {
      throw new Error(`candidate step ${step} failed: ${cause.message}`, { cause });
    }
  };
  assert.match(observed.productSha, /^[0-9a-f]{40}$/);
  const { clock, query, availability, preview, approval, publication } = observed;
  verify(1, () => {
    assert.deepEqual(clock.beforeDue, []);
    assert.deepEqual(clock.spring, fixture.spring);
    assert.deepEqual(clock.fall, fixture.fall);
    assert.deepEqual(clock.offlineBeforeStop, [fixture.offline.consumed]);
    assert.deepEqual(clock.offlineAfterRestart, [fixture.offline.consumed, fixture.asOf]);
    assert.equal(clock.offlineNextAt, fixture.offline.nextAt);
  });
  verify(2, () => {
    assert.deepEqual(query, {
      asOf: fixture.asOf,
      rows: [{
        id: fixture.targetId, revision: targetRevision, source: "native",
        status: "todo", readiness: "ready", estimatedMinutes: fixture.minutes,
      }],
    });
  });
  verify(3, () => {
    assert.deepEqual(availability, {
      working: [fixture.working], busy: [{ id: fixture.busyEventId, span: fixture.busy }],
      free: [fixture.slot],
    });
  });
  verify(4, () => {
    unchanged(preview.vault);
    assert.equal(preview.vault.before.find(({ path }) => path === targetPath)?.sha256, targetRevision);
    assert.deepEqual(preview.blocks, []);
    assert.match(preview.id, uuid);
    assert.match(preview.blockId, uuid);
    assert.notEqual(preview.blockId, fixture.targetId);
    for (const rows of [preview.first, preview.duplicateTick, preview.restart]) {
      proposal(rows, preview.id, preview.blockId, "pending");
    }
    for (const point of ["beforeProposalWrite", "afterProposalWriteBeforeConsume"]) {
      const recovery = preview.crash[point];
      unchanged(recovery.vault);
      assert.deepEqual(recovery.blocks, []);
      assert.match(recovery.id, uuid);
      assert.match(recovery.blockId, uuid);
      proposal(recovery.recovered, recovery.id, recovery.blockId, "pending");
      proposal(recovery.replayed, recovery.id, recovery.blockId, "pending");
      if (point === "afterProposalWriteBeforeConsume") {
        proposal(recovery.beforeRestart, recovery.id, recovery.blockId, "pending");
      } else {
        assert.deepEqual(recovery.beforeRestart, []);
      }
    }
  });
  verify(5, () => {
    assert.deepEqual(approval.reject.outcome, "rejected");
    assert.deepEqual(approval.stale.outcome, "stale_revision");
    assert.notEqual(approval.stale.currentTargetRevision, targetRevision);
    assert.match(approval.stale.currentTargetRevision, /^[0-9a-f]{64}$/);
    assert.deepEqual(approval.conflict.outcome, "occupancy_conflict");
    assert.equal(approval.conflict.currentTargetRevision, targetRevision);
    assert.equal(approval.conflict.eventId, fixture.conflictEventId);
    for (const branch of [approval.reject, approval.stale, approval.conflict]) {
      unchanged(branch.vault);
      assert.deepEqual(branch.blocks, []);
    }
  });
  verify(6, () => {
    assert.equal(publication.id, preview.id);
    const block = {
      id: preview.blockId, targetId: fixture.targetId, slot: fixture.slot,
      availability: "busy", source: "scheduler",
    };
    const vault = publication.vault;
    assert.deepEqual(vault.before, preview.vault.before);
    const newFiles = vault.after.filter(({ path }) => !vault.before.some((file) => file.path === path));
    assert.equal(newFiles.length, 1);
    assert.equal(newFiles[0].path, publication.documentPath);
    assert.deepEqual(vault.after.filter(({ path }) => path !== publication.documentPath), vault.before);
    for (const turn of [publication.first, publication.duplicateApproval, publication.duplicateTick, publication.restart]) {
      assert.deepEqual(turn.blocks, [block]);
      assert.deepEqual(turn.vault, vault.after);
      proposal(turn.proposals, preview.id, preview.blockId, "applied");
    }
    assert.deepEqual(publication.first.receiptIds, [preview.blockId]);
    assert.deepEqual(publication.duplicateApproval.receiptIds, [preview.blockId]);
  });
}

if (import.meta.main) {
  const input = process.argv[2];
  assert(input, "usage: bun accept-candidate.mjs <candidate-observations.json>");
  acceptCandidate(JSON.parse(readFileSync(input, "utf8")));
}
