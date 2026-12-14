---
source: gstack
upstream: garrytan/gstack review/checklist.md @ 48c50b7acc02
roles: reviewer
---
Make a critical pass over the change before anything else, and read code outside the change where these call for it.

Data safety: string-built queries instead of parameters; check-then-set races that should be one atomic update; writes that bypass model validation; queries inside loops.
Concurrency: read-check-write or find-or-create without a uniqueness constraint; status transitions that are not conditional on the old status.
Trust boundaries: model or user output written to storage, sent on, fetched as a URL or executed without format, shape or allowlist checks; untrusted HTML rendered raw.
Command injection: a shell command built by string interpolation instead of an argument array.
Value completeness: a new enum value, status, tier or a loosened input check. Read every consumer that switches on, filters by or displays the value, including allowlists of its siblings; the broken consumer is usually outside the change.
Gate integrity: a test removed or disabled, an assertion or threshold relaxed, a timeout raised, a snapshot changed without its owning test, a suppression added. These are findings unless a visible measurement justifies them.

Severity:
- A verified behavioral defect (it would fail a test, break production, or lose data or secrets) is critical. Never downgrade a verified bug.
- A silently bypassed safety check, validation or policy is critical, as is a broken command-line or API contract (a bad flag, exit 0 on error).
- Nits, docs, guesses and simplifications are informational, never critical.
- One root cause is one finding, at its highest severity.
- A blocking finding names the file and line, quotes the code, and states the input that triggers it and the path it takes.
