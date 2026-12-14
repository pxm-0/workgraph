---
source: pstack
upstream: cursor/plugins pstack/skills/principle-boundary-discipline/SKILL.md @ 0a7e681e52d4
roles: worker, reviewer
---
Validate, narrow types and handle errors where data crosses a system boundary: command-line arguments, config files, external APIs, the network. Inside, trust the types: no re-validation and no redundant null checks.

Parse raw data into domain types at the boundary, and keep transport and framework types out of the core.

Two questions for any check you are about to write. Is this data crossing a boundary right now? If not, the check is redundant. Can this logic be a pure function the outer layer just calls? If yes, extract it.
