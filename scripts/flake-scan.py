#!/usr/bin/env python3
"""Flaky checks in past runs, from the run journals (~/.workgraph/runs/*/journal.jsonl).

Step 0 of the flaky check triage proposal (docs/design/flake-triage-proposal.md): before more
triage is built, how often did a check give two answers for the same code, and how many Fixer
calls did that cost?

    python3 scripts/flake-scan.py                     # the default runs dir
    python3 scripts/flake-scan.py --runs DIR --repo owner/name
    python3 scripts/flake-scan.py --json              # machine-readable

What it counts, per repo:

- certain flakes: one check, one tree hash, two answers. Either the kernel's own reruns
  disagreed (the `attempts` of a `checks_run` result), or a later run of the check at the same
  tree in the same run gave another exit code.
- wasted Fixer calls: `fix:` calls made between a certain flake's failure and its pass at the same
  tree. The tree did not change, so those Fixers changed nothing that mattered.
- baseline disagreements: a check that failed at `check:baseline` in one run and passed there in
  another run of the same repo. The code may differ between runs, so these are only suspects.

Stdlib only. Read-only: it never writes a journal. A line that is not JSON is skipped and counted.
"""

import argparse
import glob
import json
import os
import sys
from collections import defaultdict

MIN_RUNS = 20  # below this, wait
SUSPECT_SHARE = 0.05  # with no certain flake, below this share of Fixer calls, close the proposal


def read_journal(path):
    events, bad = [], 0
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                events.append(json.loads(line))
            except json.JSONDecodeError:
                bad += 1
    return events, bad


def scan_run(events):
    """(repo, run summary) for one run's events, in journal order."""
    repo = next((e.get("repo") for e in events if e.get("kind") == "run_started"), None) or "?"
    flakes, fix_calls, wasted = [], 0, 0
    baseline = {}
    open_fail = {}  # (check, tree) -> fix calls seen since that failure
    seen = {}  # (check, tree) -> set of exit codes
    for e in events:
        kind = e.get("kind")
        if kind == "command" and str(e.get("label", "")).startswith("fix:"):
            fix_calls += 1
            for k in open_fail:
                open_fail[k] += 1
            continue
        if kind != "checks_run":
            continue
        label, tree = e.get("label", ""), e.get("tree", "")
        for r in e.get("results") or []:
            name, code = r.get("name"), r.get("exit")
            if name is None or code is None:
                continue
            attempts = r.get("attempts") or [code]
            key = (name, tree)
            if label == "check:baseline":
                baseline[name] = code == 0
            if any(a == 0 for a in attempts) and any(a != 0 for a in attempts):
                flakes.append({"check": name, "tree": tree, "label": label, "how": "reruns", "attempts": attempts})
            codes = seen.setdefault(key, set())
            if code == 0 and key in open_fail:
                flakes.append({"check": name, "tree": tree, "label": label, "how": "same tree passed later",
                               "fixCallsBetween": open_fail[key]})
                wasted += open_fail.pop(key)
            elif code != 0 and not codes:
                open_fail[key] = 0
            codes.add(code == 0)
    return repo, {"flakes": flakes, "fixCalls": fix_calls, "wastedFixCalls": wasted, "baseline": baseline}


def summarize(runs, only_repo=None):
    by_repo = defaultdict(lambda: {"runs": 0, "flakes": [], "fixCalls": 0, "wastedFixCalls": 0,
                                   "baselineRuns": defaultdict(lambda: [0, 0])})
    for repo, r in runs:
        if only_repo and repo != only_repo:
            continue
        s = by_repo[repo]
        s["runs"] += 1
        s["flakes"].extend(r["flakes"])
        s["fixCalls"] += r["fixCalls"]
        s["wastedFixCalls"] += r["wastedFixCalls"]
        for name, passed in r["baseline"].items():
            s["baselineRuns"][name][0 if passed else 1] += 1
    out = {}
    for repo, s in sorted(by_repo.items()):
        disagree = sorted(n for n, (p, f) in s["baselineRuns"].items() if p and f)
        flaky_checks = sorted({f["check"] for f in s["flakes"]})
        out[repo] = {
            "runs": s["runs"],
            "certainFlakes": len(s["flakes"]),
            "flakyChecks": flaky_checks,
            "fixCalls": s["fixCalls"],
            "wastedFixCalls": s["wastedFixCalls"],
            "baselineDisagreements": disagree,
            "flakes": s["flakes"],
        }
    return out


def decide(summary):
    runs = sum(r["runs"] for r in summary.values())
    flakes = sum(r["certainFlakes"] for r in summary.values())
    fixes = sum(r["fixCalls"] for r in summary.values())
    wasted = sum(r["wastedFixCalls"] for r in summary.values())
    suspects = sum(len(r["baselineDisagreements"]) for r in summary.values())
    if runs < MIN_RUNS:
        return f"wait: {runs} runs, fewer than {MIN_RUNS}"
    if flakes == 0 and (wasted / fixes if fixes else 0) < SUSPECT_SHARE and suspects == 0:
        return "close: no certain flakes; keep only the baseline rerun (flake_reruns = 1)"
    return (f"build Phases 1 and 2: {flakes} certain flakes, {wasted} of {fixes} Fixer calls wasted, "
            f"{suspects} baseline disagreements")


def main(argv):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--runs", default=os.path.expanduser("~/.workgraph/runs"))
    p.add_argument("--repo", help="only this owner/name")
    p.add_argument("--json", action="store_true")
    a = p.parse_args(argv)
    paths = sorted(glob.glob(os.path.join(a.runs, "*", "journal.jsonl")))
    runs, bad = [], 0
    for path in paths:
        try:
            events, b = read_journal(path)
        except OSError as e:
            print(f"skipped {path}: {e}", file=sys.stderr)
            continue
        bad += b
        runs.append(scan_run(events))
    summary = summarize(runs, a.repo)
    decision = decide(summary)
    if a.json:
        print(json.dumps({"repos": summary, "badLines": bad, "decision": decision}))
        return 0
    if not summary:
        print(f"no runs under {a.runs}")
    for repo, r in summary.items():
        print(f"{repo}: {r['runs']} runs, {r['certainFlakes']} certain flakes "
              f"({', '.join(r['flakyChecks']) or 'none'}), "
              f"{r['wastedFixCalls']} of {r['fixCalls']} Fixer calls wasted")
        if r["baselineDisagreements"]:
            print(f"  baseline disagreements (suspects): {', '.join(r['baselineDisagreements'])}")
    if bad:
        print(f"{bad} journal lines were not JSON and were skipped")
    print(f"decision: {decision}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
