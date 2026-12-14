---
source: pstack
upstream: cursor/plugins pstack/skills/benchmark-checklist/SKILL.md @ 0a7e681e52d4
roles: worker, fixer, reviewer
playbooks: perf
---
Before you trust a performance number, answer each question with evidence from a run.

1. Why not double? Name the limiter (CPU, I/O, a lock, the network), found in a run you do not report.
2. Was it tuned? Both sides run the way production runs them: release builds, the same flags, data and cache state.
3. Did it break limits? Check the arithmetic against disk, network and core capacity.
4. Did it error? Count failures and check outputs are correct, not just present. Rejections are fast.
5. Does it reproduce? Alternate the sides at least five times each and compare medians. A gap smaller than the run-to-run range is no difference.
6. Does it matter? Measure the end-to-end path a user waits on, and report a micro result as a share of it.
7. Did it even happen? Confirm the work ran inside the timed region and its result was used.

Report the verdict first (faster, slower, no measurable difference, or inconclusive), then the number with its unit, run count, range and limiter. Call it inconclusive when you cannot name the limiter or could not check questions 4 and 7.
