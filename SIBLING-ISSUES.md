# Moved

This file used to hold the investigation notes on the sibling defects found
while chasing Bug A. Its content is now split across the dossier:

- Bugs B & C (retained-bin entries, the production incident):
  [`reports/bugs-b-c-retained-bin-entries.md`](reports/bugs-b-c-retained-bin-entries.md)
- Bug D (unaligned dedicated buffer):
  [`reports/bug-d-unaligned-slab-buffer.md`](reports/bug-d-unaligned-slab-buffer.md)
- Bug E (`Camera` re-insert crash):
  [`reports/bug-e-camera-reinsert-crash.md`](reports/bug-e-camera-reinsert-crash.md)
- Bug F (the bug-C ghost in a retained *sorted* phase, where its stale
  `batch_range` swallows the live items behind it):
  [`reports/bug-f-sorted-phase-ghost.md`](reports/bug-f-sorted-phase-ghost.md)
- Findings without a standalone repro (sparse-upload scatter loss,
  re-extraction leak, `mesh_index` race, `CheckChangeTicks`):
  [`reports/further-findings.md`](reports/further-findings.md)
- Notes on the existing upstream issue #25276:
  [`reports/notes-issue-25276.md`](reports/notes-issue-25276.md)
- Upstream state, duplicate search, related-issue history:
  [`reports/upstream-state-2026-08-18.md`](reports/upstream-state-2026-08-18.md)

Start from the [README](README.md) for the full map.
