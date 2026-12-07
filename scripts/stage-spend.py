#!/usr/bin/env python3
"""Per-stage spend from the workgraph cost ledger (~/.workgraph/cost.jsonl).

Answers one question before anyone builds a repo context pack: how much of a task's spend
goes to the Read stage, and how many turns Read takes. If Read is a small share, a context
pack cannot pay for itself.

    python3 scripts/stage-spend.py                       # the default ledger
    python3 scripts/stage-spend.py --ledger path.jsonl --since 2026-11-01
    python3 scripts/stage-spend.py --json                # machine-readable

Stdlib only. Read-only: it never writes the ledger.

Excluded by default: replay runs (run "r-replay0", which use the replay fixtures, not a
model) and "doctor" probe calls. A cost of "unknown" (a gateway provider, or a call with
no total_cost_usd) is counted as a call and its turns are kept, but it adds nothing to cost
totals, and the unknown count is printed so the shares are not read as complete.
"""

import argparse
import json
import os
import statistics
import sys
from collections import defaultdict

STAGE_ORDER = ["read", "challenge", "work", "fix", "review", "learn", "qa", "release"]
DECISION_SHARE = 0.30  # below this share of known spend, a context pack is not worth testing


def load(path, since, include_replay):
    rows, bad = [], 0
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                bad += 1
                continue
            if r.get("stage") == "doctor":
                continue
            if not include_replay and r.get("run") == "r-replay0":
                continue
            if since and str(r.get("ts", "")) < since:
                continue
            rows.append(r)
    return rows, bad


def cost(r):
    c = r.get("cost_micros")
    return c if isinstance(c, int) else None


def pct(xs, q):
    xs = sorted(xs)
    if not xs:
        return None
    i = min(len(xs) - 1, max(0, round(q * (len(xs) - 1))))
    return xs[i]


def summarize(rows):
    by_stage = defaultdict(lambda: {"calls": 0, "known_micros": 0, "unknown": 0, "turns": []})
    runs = defaultdict(lambda: defaultdict(int))  # run -> stage -> known micros
    runs_unknown = defaultdict(int)
    read_turns_per_run = defaultdict(int)
    for r in rows:
        st, run = r.get("stage") or "?", r.get("run") or "?"
        s = by_stage[st]
        s["calls"] += 1
        c = cost(r)
        if c is None:
            s["unknown"] += 1
            runs_unknown[run] += 1
        else:
            s["known_micros"] += c
            runs[run][st] += c
        t = r.get("turns")
        if isinstance(t, int):
            s["turns"].append(t)
            if st == "read":
                read_turns_per_run[run] += t

    total = sum(s["known_micros"] for s in by_stage.values())
    stages = []
    for st in sorted(by_stage, key=lambda x: (STAGE_ORDER.index(x) if x in STAGE_ORDER else 99, x)):
        s = by_stage[st]
        stages.append({
            "stage": st,
            "calls": s["calls"],
            "unknown_cost_calls": s["unknown"],
            "known_usd": s["known_micros"] / 1e6,
            "share_of_known": (s["known_micros"] / total) if total else None,
            "turns_median": statistics.median(s["turns"]) if s["turns"] else None,
            "turns_p90": pct(s["turns"], 0.9),
            "usd_per_call": (s["known_micros"] / 1e6 / (s["calls"] - s["unknown"]))
            if s["calls"] > s["unknown"] else None,
        })

    # Per-run Read share, only for runs with a Read call and no unknown-cost call.
    shares = []
    for run, st in runs.items():
        if runs_unknown[run] or "read" not in st:
            continue
        t = sum(st.values())
        if t:
            shares.append(st["read"] / t)
    read = next((s for s in stages if s["stage"] == "read"), None)
    return {
        "calls": len(rows),
        "runs": len({r.get("run") for r in rows}),
        "known_usd": total / 1e6,
        "unknown_cost_calls": sum(s["unknown"] for s in by_stage.values()),
        "stages": stages,
        "read_share_per_run": {
            "runs": len(shares),
            "median": statistics.median(shares) if shares else None,
            "p10": pct(shares, 0.1),
            "p90": pct(shares, 0.9),
        },
        "read_turns_per_run_median": statistics.median(read_turns_per_run.values())
        if read_turns_per_run else None,
        "verdict": verdict(read, shares),
    }


def verdict(read, shares):
    if not read or not shares:
        return "no data: no run with a Read call and fully known cost"
    m = statistics.median(shares)
    if len(shares) < 10:
        return f"too few runs ({len(shares)}) to decide; median Read share {m:.0%}"
    if m < DECISION_SHARE:
        return f"skip the context pack: median Read share {m:.0%} is under {DECISION_SHARE:.0%}"
    return (f"worth an A/B on eval/replay: median Read share {m:.0%}, "
            f"median Read turns {read['turns_median']}")


def fmt(x, kind):
    if x is None:
        return "-"
    return {"usd": f"${x:,.2f}", "pct": f"{x:.0%}", "num": f"{x:g}"}[kind]


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--ledger", default=os.path.expanduser("~/.workgraph/cost.jsonl"))
    ap.add_argument("--since", help="ISO date or timestamp prefix; earlier lines are skipped")
    ap.add_argument("--include-replay", action="store_true")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()
    try:
        rows, bad = load(a.ledger, a.since, a.include_replay)
    except FileNotFoundError:
        sys.exit(f"no ledger at {a.ledger}")
    out = summarize(rows)
    out["unparseable_lines"] = bad
    if a.json:
        print(json.dumps(out, indent=2))
        return
    print(f"{out['calls']} calls in {out['runs']} runs, known spend {fmt(out['known_usd'], 'usd')}, "
          f"{out['unknown_cost_calls']} calls with unknown cost, {bad} unparseable lines\n")
    hdr = f"{'stage':<10}{'calls':>7}{'unknown':>9}{'known':>12}{'share':>8}{'$/call':>9}{'turns p50':>11}{'p90':>6}"
    print(hdr)
    print("-" * len(hdr))
    for s in out["stages"]:
        print(f"{s['stage']:<10}{s['calls']:>7}{s['unknown_cost_calls']:>9}"
              f"{fmt(s['known_usd'], 'usd'):>12}{fmt(s['share_of_known'], 'pct'):>8}"
              f"{fmt(s['usd_per_call'], 'usd'):>9}{fmt(s['turns_median'], 'num'):>11}"
              f"{fmt(s['turns_p90'], 'num'):>6}")
    r = out["read_share_per_run"]
    print(f"\nRead share per run ({r['runs']} runs with fully known cost): "
          f"median {fmt(r['median'], 'pct')}, p10 {fmt(r['p10'], 'pct')}, p90 {fmt(r['p90'], 'pct')}")
    print(f"Verdict: {out['verdict']}")


if __name__ == "__main__":
    main()
