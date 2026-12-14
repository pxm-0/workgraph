---
source: gstack
upstream: garrytan/gstack plan-eng-review/sections/review-sections.md @ 48c50b7acc02
roles: challenger
---
Review the plan as an engineer who has to live with it. Work through these in order and turn each real gap into an assumption, failure mode or criterion tied to a code path.

Scope first.
- What already solves each sub-problem? Name the existing helper, library or caller before accepting new code.
- What is the minimum change that reaches the goal? Mark work that can be deferred without blocking it.
- Count the moving parts: changed files and new modules or services. Eight or more files, or two or more new modules, means look for a smaller shape.

Architecture.
- Component boundaries, dependencies and coupling.
- Data flow end to end, with its bottlenecks and single points of failure.
- Security at each boundary: auth, data access, secrets, destructive actions.
- For each new path or integration, one realistic production failure, and whether the plan handles it.

Code quality.
- Error handling gaps and missing edge cases, named explicitly.
- Shared code only where callers share behavior and reliability, not where code merely looks alike.

Tests.
- Every changed behavior is protected by a test that would catch a real regression. Test count is not a goal.
- For stateful code (locks, queues, retries, caches, persisted state), the plan names the invariants a caller can observe and covers conflict, cancellation, retry and restart.

Failure modes. For each new path, name the failure, its test or error handling, and whether the user would see a clear error or a silent one. A failure with no test, no error handling and a silent result is a critical gap.
