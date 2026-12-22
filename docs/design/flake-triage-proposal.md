# Proposal: flaky check triage

Status: Phase 0 and Phase 1 built on branch `claude/flake-triage` (off by default:
`[limits].flake_reruns = 0`). Phases 2 to 4 are proposed. Base: plugin 0.5.0.

**As built (Phase 1).** `checks::run_with` reruns a failed check up to `flake_reruns` times
(compiled maximum `MAX_FLAKE_RERUNS = 2`) at the same tree, and stops at the first pass. Every
attempt is in the `CheckResult` token (`attempts()`, `flaky()`) and in the journal's `checks_run`
event. A check flaky at the baseline stays in the gate and its later flakes count as passed; a
flake seen only after an edit counts as failed, and its output starts with `intermittent:` so the
Fixer and blame see it. The run output gains `flakyChecks`. Not rerun: `prove:` checks (their one
result is the proof), bench runs, and sandboxed checks (each sandbox job is one piece of evidence,
so the self lane, which is always tainted, never passes on a flake). `scripts/flake-scan.py` is
Step 0. Tests: `wg/tests/flake_flow.rs`, plus unit tests in `checks.rs` and `config.rs`.

Why off by default: owner decision 1 is still open, and the flow tests model "the Fixer fixed it"
as a check that fails once and then passes at an unchanged tree fingerprint, which reruns would
read as a flake.

**My answer:** yes, this belongs in workgraph, and it belongs in the kernel rather than as a separate
tool. workgraph already decides everything from check exit codes, so a check that fails at random
does more damage there than in a normal CI. The hook point is named in the code:
`wg-factory/src/plan/blame.rs` says "add a triage agent if blame is often wrong". This proposal proposes
something cheaper than an agent first: the kernel reruns a failed check at the same tree, keeps a
per-repo flake ledger, and only then decides whom to blame. A standalone `wg triage` command over
JUnit XML comes last, for use outside the pipeline.

## Problem

Every gate decision in workgraph comes from one run of each check. I found four places where a
flaky check gives a wrong answer today.

1. **The gate loses a check.** The gate is `required_checks` minus the checks that failed at
   `check:baseline` (`docs/design/factory.md` §4.1). A flaky check that happens to fail at baseline
   leaves the gate for the whole run, so the change ships without it. This weakens the main safety
   rule, and nothing in the report says why the check was dropped.
2. **Fix rounds are spent on nothing.** A flaky failure after a layer goes to
   `blame()`, which usually finds no path in the output and blames the whole layer. Every unit then
   gets a Fixer, one tier up per round, for up to `max_fix_rounds = 3`. A Fixer can say "not my
   unit" through `blocked`, but the units stay suspect until the check passes.
3. **Memory learns the wrong lesson.** When the next check run passes by chance, the round looks
   like a successful fix. Learn turns "fixed failures into rules", so the repo gains a rule against
   a failure that never had a cause. The model stats also record a first-pass failure against the
   unit's tier, which slows down the move to cheaper tiers.
4. **Real races look like flakes, and the reverse.** A change can introduce a race condition. A
   policy of "retry until green" would hide exactly the bug the gate exists to catch, so the fix
   cannot be a blind retry.

## Step 0: measure before building (the go/no-go)

The run journals already hold the data. Each `checks_run` event records the label, the tree hash
and each check's exit code. A script, `scripts/flake-scan.py`, would report:

- failures followed by a pass of the same check **at the same tree** (a certain flake);
- failures where every blamed Fixer answered `blocked` and the next run passed;
- checks that failed at baseline in one run and passed at baseline in another run of the same repo
  with no change to the check's files;
- the fix rounds and model calls spent on each of the above.

Decide as follows:

- **Fewer than 20 runs in the journals:** wait.
- **No certain flakes and under 5% of fix rounds on suspected ones:** close this proposal, keep only
  item 1 of Phase 1 (the baseline rerun), because it is a safety fix and costs no model calls.
- **Otherwise:** build Phases 1 and 2, then decide on 3 and 4 from the new numbers.

For this estimate I assume that a pass at an identical tree hash means the code was the same. It
does not rule out a test that depends on the clock, the network or the machine, but those are
flakes for our purposes.

## Goals

- A flaky check never leaves the gate by chance.
- No Fixer call is spent on a failure the kernel can show to be intermittent and already known.
- Learn and the model stats never count a flaky failure.
- The owner sees every flake, with its evidence, in the run output and the shift report.
- No check is ever skipped, weakened or quarantined by the factory.

## Non-goals

- Automatic quarantine or skipping of tests. This conflicts with "never weaken, skip or delete a
  test" in `prompts/fix.md`. The factory proposes; the owner decides.
- Running a single failing test. The kernel only runs owner-approved check strings, so it will not
  build per-test commands from LLM or test output.
- Machine-learned flake prediction, and sharing flake data across repos.

## Design

### 1. Rerun on failure, in the kernel

When a check fails, `wg/src/checks.rs` reruns that check at the same tree before it returns the
result. The number of reruns is `flake_reruns` in `factory.toml` (default 1, compiled maximum 2).
Reruns cost wall time only, never a model call, and they happen only on failure. In a tainted task
the reruns are extra steps in the same sandbox job, so they never fall back to the Mac.

Each `CheckResult` gains a verdict:

| Verdict | Meaning |
|---|---|
| `pass` | first attempt passed |
| `fail` | every attempt failed |
| `flaky` | attempts disagreed at the same tree |

The journal's `checks_run` event records every attempt, so Step 0's script keeps working.

### 2. Gate rules for a flaky result

These rules are the core of the proposal, because they decide whether triage makes the gate stronger or
weaker.

- **At baseline**, a `flaky` check stays in the gate. Today it would be dropped. This strictly
  strengthens the gate.
- **After an edit**, a `flaky` check counts as passed only if it is **known flaky**: it was flaky
  at this run's baseline, or its ledger score (below) is at or above `flaky_threshold`. The result
  is still marked `flaky` in the token, the report and the PR body.
- **After an edit, not known flaky**, a `flaky` result is treated as a failure and goes to the fix
  loop, with the problem described to the Fixer as intermittent. This is how a race introduced by
  the change gets caught rather than retried away.
- **In the self lane** (`pipelines/self.toml`), a `flaky` result is always a failure. The factory
  must not be able to pass its own gate on a flake.

### 3. A flake ledger in per-repo memory

The kernel keeps a `checks` section in `~/.workgraph/memory/<owner>__<repo>.json`:

```json
"checks": {
  "test": { "runs": 41, "flips": 3, "lastFlip": "2026-12-10", "sigs": ["npm test | FAIL ..."] }
}
```

A flip is a disagreement at one tree. The score is flips ÷ runs, Laplace-smoothed, over the last
`WINDOW` runs, so a check that was fixed decays back to trusted. The kernel writes the ledger with
the same rules as the rest of memory: validate, write atomically, and never overwrite a file it
could not parse. `wg-factory` only reads the score.

### 4. Learn and model stats skip flakes

A failure with verdict `flaky`, or whose signature (`plan/signature.rs`) is in the ledger's `sigs`,
is excluded from rule creation and from tier pass/fail counts. Learn may still propose a guardrail
such as "check `test` flipped 3 times in 41 runs; consider fixing or quarantining it", in the
existing retro style, never applied unasked.

### 5. Better blame with JUnit (Phase 3)

`CheckEntry` gains an optional `junit = "<glob>"`. After a check runs, the kernel parses the JUnit
XML it wrote, and blame uses the failing tests' file paths rather than a substring search of the
last part of the output. Flake scores then work per test as well as per check. Parsing is a trust
boundary, so the XML is size-limited and handled as untrusted data (`wg/src/untrusted/`).

### 6. `wg triage` (Phase 4)

A standalone subcommand that reads JUnit XML from many CI runs and prints one JSON line, as every
`wg` command does:

```
wg triage --junit 'artifacts/*/junit.xml' --latest artifacts/run-118/junit.xml
```

It reports a flake score per test and a verdict for each failure in the latest run (`likely real`,
`likely flaky`, `new`). It reuses the scoring code in `wg-factory`, so the pipeline and the command
cannot disagree. This is the "build triage CLI" from the sandbox scan, and it is useful to Claude
Code or Codex running in any CI, not only under workgraph.

## Where the changes land, and who can make them

| Change | Path | Protected? |
|---|---|---|
| Reruns, verdicts, journal | `wg/src/checks.rs`, `wg/src/tokens.rs` | yes |
| Gate rules for `flaky` | `wg/src/engine/command_check.rs` | yes |
| Ledger read and write | `wg/src/` memory code | yes |
| Score, blame, Learn and stats filters | `wg-factory/src/plan/blame.rs`, `learn/` | no (editable) |
| Config keys | `wg/src/config.rs` | yes |
| Report section | `wg/src/shift/report.rs` | yes |
| `wg triage` | new `wg/src/triage.rs` | yes |

Everything that runs a process, decides a gate or writes memory stays in `wg/`, as `CLAUDE.md`
requires. The scoring and filtering are pure functions, so they live in `wg-factory` and stay
`no_std` with zero dependencies. No change here may weaken an existing check.

## Evaluation

- **Replay fixture.** Add an `eval/replay/` case with a check that fails on every third invocation
  (a counter file, so it is deterministic). Expected: the check stays in the gate, zero Fixer calls
  are spent on it, Learn writes no rule, and the report lists it as flaky.
- **Race fixture.** A task whose change introduces a real intermittent failure. Expected: the
  result is `flaky`, not known flaky, so it goes to the fix loop and the run does not pass on a
  lucky rerun.
- **Before and after**, on the same repos, with Step 0's script: fix rounds spent on flakes,
  whole-layer blame rate, rules created from flaky failures, and checks dropped from the gate at
  baseline.

## Expected return

The safety gain (no check dropped by chance) holds even if flakes are rare, and it costs no model
calls. The cost gain depends on Step 0. Each flake avoided saves between one and
`units × max_fix_rounds` Fixer calls, each one tier above the unit's own. I do not have run data,
so I cannot put a number on this yet.

## Owner decisions needed

1. Default `flake_reruns`: 1 (recommended) or 2.
2. `flaky_threshold` for "known flaky": I suggest a smoothed score of 0.05 over at least 10 runs.
3. Whether a known-flaky pass after an edit may reach a ready PR, or should always park for you.
4. Whether Phase 4 (`wg triage`) ships in the `wg` binary or as its own small crate.

## Phases

| Phase | Scope | Model calls added |
|---|---|---|
| 0 | `scripts/flake-scan.py` and the go/no-go | none |
| 1 | reruns, verdicts, baseline rule, gate rules, report section | none |
| 2 | ledger, Learn and model-stat filters, guardrail proposals | none |
| 3 | JUnit parsing and per-test blame | none |
| 4 | `wg triage` | none |

This proposal does not prove that flakes are common in the repos workgraph runs on. It only shows that
when they happen, the current design pays for them in gate strength, Fixer calls and memory.
Further research is required, and Step 0 is that research.
