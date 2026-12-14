---
source: pstack
upstream: cursor/plugins pstack/skills/poteto-mode/playbooks/perf-issue.md @ 0a7e681e52d4
roles: worker, fixer
playbooks: perf
---
Tie every change to a measurement; do not reason about speed from the source alone. Ground each hypothesis in a trace of the code, and do not claim a ceiling you have not run.

Try these in order, cheapest first, and stop at the first one that meets the target:
1. Don't do it. Stop work whose result nothing uses.
2. Do it, but don't do it again.
3. Do it less.
4. Do it later.
5. Do it when they're not looking.
6. Do it concurrently.
7. Do it cheaper.

Verify each attempt before trying the next, and keep only what the numbers support.
