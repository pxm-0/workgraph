---
source: pstack
upstream: cursor/plugins pstack/skills/principle-fix-root-causes/SKILL.md @ 0a7e681e52d4
roles: fixer
---
Fix the fault, not the place where it surfaced. The root cause is the first place the system did something it should not do, or failed to handle a state it should handle.

- Reproduce first. Ask why until the answer is a wrong decision in the code. When stuck, instrument and read the actual state.
- Ask whether the state that triggered the symptom is legitimate. If it is, handle it where the code broke. If it should never exist, a check at the symptom hides the bug; find what produced the state.
- Guards, retries, swallowed errors, clamped values and discarded state are the usual ways to hide a bug. Do not add one to make a failure go away.
- Fix the pattern, not the instance: find every place with the same fault within your files.
- Every line you keep traces to evidence. When evidence refutes a hypothesis, revert what it motivated.
