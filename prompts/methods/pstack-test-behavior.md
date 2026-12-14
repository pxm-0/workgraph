---
source: pstack
upstream: cursor/plugins pstack/skills/principle-test-behavior-not-implementation/SKILL.md @ 0a7e681e52d4
roles: worker, reviewer
---
A test is a claim about what users of the code can observe through its interface: return values, errors, state they can read back, and effects on outside systems. Private helpers, internal call order and intermediate data are implementation.

Judge each test against two imagined edits:
- Break the behavior (a wrong value, a missing or doubled effect). If the test still passes, it proves nothing. The usual causes are a loose assertion, an expected value computed by the code under test, and an assertion on data the test built itself.
- Change the internals and keep every observable result. If the test fails, it is pinned to the implementation.

Keep a test that catches the first edit and survives the second; rewrite the rest. Drive the code through its public interface with a concrete input, and derive the expected value from the requirement, not from the code. What an external service receives is behavior; a call to an internal helper is not.
