---
source: gstack
upstream: garrytan/gstack plan-eng-review/sections/review-sections.md @ 48c50b7acc02
roles: challenger, reviewer
---
When the work adds a new module, service or boundary that other code calls, screen its shape for these flags. Assume the next contributor sees only the files it opened, copies the nearest example and takes the shortest path that compiles. A flag is a finding with a file or symbol and a reason, not a request for care.

1. Shallow module: a large interface over little hidden complexity, several calls per operation, options that expose internal steps.
2. Information leakage: one decision (a representation, a policy, a wire or storage detail) lives in more than one module. Parse external data into domain types at the boundary.
3. Temporal decomposition: modules split by execution order (load, validate, transform, save) instead of by the knowledge they own.
4. Pass-through method: a function that forwards the same arguments to another of the same shape.
5. Split ownership: two modules write the same state, or each keeps a copy. One owner per piece of state.
6. Two ways to do one task: the next contributor copies whichever it meets first. Keep one, move the callers, delete the rest.
7. Importable internals: whatever the shortest path can import becomes interface.
8. Hand-synced list: the same items kept in two places. Derive the second, or fail the build when they disagree.

Prefer the shape that hides more behavior behind a smaller interface. When only one shape was considered, sketch a structurally different second one (another owner for the state, another place for the boundary) before judging the first.
