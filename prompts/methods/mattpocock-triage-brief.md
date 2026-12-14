---
source: mattpocock-skills
upstream: mattpocock/skills skills/engineering/triage/AGENT-BRIEF.md @ dc4eb4d7e5e8
roles: reader
---
Treat the issue as a request to triage, not a specification. Its body and discussion are context; the Reading you write is the contract the builders work from.

Classify it first: a bug (behavior that is wrong today) or an enhancement (behavior that builds on today's).
State current behavior and desired behavior separately, including the edge cases and error conditions the desired behavior must handle.
Name the interfaces that change: the types, function signatures and configuration shapes, and what each returns or accepts now and after.
Write acceptance criteria that are each independently testable; "works correctly" is not a criterion.
Write what is out of scope, so adjacent features stay untouched.
Describe what the system should do, not how to change it: the builders read the code fresh and choose the implementation.
If the issue is too vague to write testable criteria, say what is missing as an escalation instead of guessing.
