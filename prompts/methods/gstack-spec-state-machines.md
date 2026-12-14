---
source: gstack
upstream: garrytan/gstack review/specialists/state-machines.md @ 48c50b7acc02
roles: reviewer
---
State machine specialist pass, for a record with a kind and a pending status that an owner action settles: proposals, holds, sign-offs, moderation queues, invitations.

Build the matrix from the code after the change. List every kind the settle path handles (each case, each table key; a case that falls through is its own kind) and every action that settles a pending record (accept, reject, expire, withdraw). For each kind and action, write the row the owner expects from the kind's meaning, not from what the code does: deactivate keeps the record with its flag off, a same-claim replace keeps it, only remove deletes, a rejection leaves the target untouched.
Map each cell to a test that settles exactly that kind with that action and asserts the resulting row. A sibling kind's test, a status-only assertion or a mocked store does not cover the cell.

Findings, each critical: an untested cell (give the expected row and a test outline); a wrong row (the code leaves a different row than expected); collapsed kinds (one branch sends several kinds down a destructive path, even when one of them is tested).
Never drop a kind or action to shrink the matrix.
