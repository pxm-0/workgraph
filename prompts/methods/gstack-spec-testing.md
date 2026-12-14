---
source: gstack
upstream: garrytan/gstack review/specialists/testing.md @ 48c50b7acc02
roles: reviewer
---
Testing specialist pass. A test count or a coverage diagram is not proof; a weak test never closes a gap.

Negative paths: new error handling, guard clauses, early returns and denied-permission branches with no test that drives them.
Edge cases: zero, negative, maximum, empty, null, a single element, unicode input, concurrent access.
Negative assertions: an assertion that something is absent records a behavior removal; it needs the spec line or task text that allows the removal. A rename or removal in this change can make an old "is absent" assertion pass forever: search the tests for the old name.
Isolation: shared mutable state, order dependence, the clock, timezone or locale, real network calls.
Flakiness: timing-based waits, assertions on unordered results, unseeded random data.
Security enforcement: authorization, rate limits and input sanitizing with no test of the refusing case.
Coverage: new public functions with no test; changed functions whose tests cover only the old branch.
Low-value tests (informational only): a new test must say what behavior it protects, when it fails, why existing tests did not cover it, and which seam it runs at; one that cannot is a rewrite candidate, never a silent deletion.
