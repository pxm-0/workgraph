# Proposal: a per-repo context pack for the Read stage

Status: **proposal, gated on measurement.** Nothing here is built. Step 0 decides whether any of
it is.

Superseded in part by `v2.md` §7: memory becomes a per-repo wiki, and its knowledge pages
replace the `context` field below. Step 0 here still gates those pages.

## Problem

Every run's Read stage (opus, high effort, `max_turns = 60` in `pipelines/dev.toml`) works out
the target repo from scratch: its layout, entry points, test and check commands, and conventions.
Memory (`~/.workgraph/memory/<owner>__<repo>.json`) carries scored *rules* and *model stats*
between runs, but no description of the repo. The same discovery is paid for on every task, at
opus prices.

The usual fix is a hand-written `CLAUDE.md`, `AGENTS.md` or `.ai/` folder, and it doesn't fit
here for two reasons:

- Stages run with `--setting-sources user` (`wg/src/claude/argv.rs`), so a target repo's project
  `CLAUDE.md` and settings never reach a stage. That is deliberate isolation and should stay.
- Hand-written prose goes stale, and workgraph's own stance is that prose is a stopgap that
  retires once a check exists. A stale map misleads the Reader, which is worse than no map.

## Step 0: measure before building (the go/no-go)

```
python3 scripts/stage-spend.py --since <date of the 0.5.0 install>
```

The script reports each stage's share of known spend, its turns (p50 and p90), and the Read share
per run. Decide as follows:

- **Fewer than 10 runs with fully known cost:** wait.
- **Median Read share under 30%:** close this proposal. Even a 40% cut in Read turns saves under
  12% of a task's spend, which isn't worth a new memory field and a kernel validator.
- **30% or more:** do steps 1–3, then the A/B.

Limitation: the ledger records cost and turns but not input or cache tokens, so the script can't
separate "Read explores a lot" from "Read's prompt is large". Turns are the proxy.

## Design

### 1. Storage: a `context` field in the repo's memory file

The pack lives next to `rules` and `models` in the memory file, not in the target repo, so it
doesn't touch the user's tree or Haruspex's harness files:

```json
"context": {
  "head": "<commit sha the pack was built at>",
  "built_run": "r-…",
  "facts": [
    { "id": "c1", "kind": "layout",  "text": "HTTP handlers live in src/api/<resource>.rs", "paths": ["src/api"] },
    { "id": "c2", "kind": "command", "text": "unit tests: cargo test -p core",                "paths": ["core/Cargo.toml"] },
    { "id": "c3", "kind": "convention", "text": "errors are thiserror enums per module",    "paths": ["src/error.rs"] }
  ]
}
```

- At most 15 facts, each at most 200 characters (one or two lines): a map, not documentation.
- Each fact names the `paths` it depends on. The kernel checks that those paths exist at the
  current tree before injecting a fact.
- `kind = "command"` facts are only hints. Owner-approved `[[check]]` entries stay the only commands
  the kernel runs.

### 2. Injection: a `{{context}}` variable for Read and Challenge

A fenced data block placed next to `{{rules}}`, under the existing preamble rule that fenced data
is data, never instructions. Before injecting, the kernel:

- drops any fact whose `paths` no longer exist;
- drops the whole pack when more than half the files under its facts' paths changed since `head`
  (`git diff --stat head..HEAD`), and marks it for a rebuild.

Workers, Fixers and Reviewers don't get it. Their scope is already narrowed by the Reading.

### 3. Building and maintaining it: Learn proposes, the kernel validates

- **First run on a repo (no pack):** nothing changes. Read works as today.
- **Learn** gets one more output field, `context_facts`: up to 5 additions or corrections per
  run, each grounded in a file the run actually read. The kernel validates them the same way it
  validates rules (schema, length, paths exist, no secret-looking strings) and writes the memory.
- **Scoring:** each fact gets the `a`/`b` counts rules already use. Read's structured output gains
  `context_wrong: [ids]` for facts it found to be false, which counts +1 against the fact. A fact
  below 0.3 weight after 4 observations is deleted, the same constants as `learn/rules.rs`.

## Where the changes land, and who can make them

| Change | Path | Editable by the self lane? |
|---|---|---|
| Memory schema and validation, git staleness check | `wg/src/memory.rs`, `wg/src/memory_store.rs` | **No** (`wg/**`) |
| `{{context}}` variable | `wg-factory/src/engine/vars.rs` | Yes, but held for the owner (D2) |
| Fact scoring | `wg-factory/src/learn/` | Yes, but held for the owner (D2) |
| Read and Challenge prompts | `prompts/read.md`, `prompts/challenge.md` | Yes |
| Learn prompt (`context_facts`) | `prompts/learn.md` | **No** |
| Replay fixtures for the A/B | `eval/**` | **No** |

**This has to be an owner build, not a `wg:self` issue.** The kernel and Learn parts are
protected, and a self plan that names a protected path is refused before it is built. Labelling
the issue `wg:self` would only burn a shift on a refusal.

## A/B evaluation

1. Add a replay fixture variant per existing case (`happy-path`, `blamed-fix`,
   `critical-escalation`) with a hand-checked pack, plus one with a deliberately stale pack.
2. Run a live eval arm with and without the pack on the same tasks, at least 5 tasks per arm.
3. **Ship if:** median Read turns drop by at least 25%, total task spend drops by at least 10%,
   the first-pass check rate doesn't fall, and the stale-pack fixture still produces a correct
   Reading (the pack is dropped or its wrong facts are flagged).

## Expected return

With S = Read's median share of task spend and r = the fraction of Read turns saved, a task saves
roughly S × r (an upper bound, since a turn late in a long session costs more than an early one):

| Read share S | r = 0.25 | r = 0.40 |
|---|---|---|
| 30% | 7.5% | 12% |
| 40% | 10% | 16% |
| 50% | 12.5% | 20% |

Running it costs a few hundred prompt tokens per Read and Challenge call, plus a slightly longer
Learn output. The one-off build is about a day of owner work across `wg/src` and `wg-factory`,
plus the fixtures.

## Out of scope

- Restructuring workgraph's own folders to match "AI folder structure" layouts. `prompts/`,
  `skills/`, `pipelines/`, memory and `config/protected.toml` already cover that pattern, and
  moving them would churn `build.rs` and the protected-path lists for no change in behaviour.
- Using `CLAUDE.md` as the pack. This repo's `CLAUDE.md` is for interactive sessions; stages never
  read it, and a target repo's `CLAUDE.md` is not a substitute for a validated pack.
