---
source: pstack
upstream: cursor/plugins pstack/skills/principle-prove-it-works/SKILL.md @ 0a7e681e52d4
roles: worker, fixer
---
Verify every result by checking the real thing directly: run the feature, read the actual value, inspect the diff. Proxies do not count: file times, your own earlier report, cached output, "it compiles".

When a check disagrees with what you expect, suspect how you observed it before you suspect the system.

Prefer a deterministic check that reruns the comparison over a one-time look. A test that exercises the behavior is that check.
