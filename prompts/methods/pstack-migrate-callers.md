---
source: pstack
upstream: cursor/plugins pstack/skills/principle-migrate-callers-then-delete-legacy-apis/SKILL.md @ 0a7e681e52d4
roles: worker
playbooks: refactor
---
When you reshape an interface, move every caller to the new shape and delete the old one in the same change. No compatibility shims and no parallel old and new paths.

Update tests to assert the new contract, and delete tests that only protect details the reshape removed.

The behavior pin for this change stays untouched and must hold before and after: a reshape changes structure, never behavior. If you find a missing feature or a real bug along the way, leave it and say so; it is separate work.
