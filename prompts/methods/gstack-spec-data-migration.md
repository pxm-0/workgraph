---
source: gstack
upstream: garrytan/gstack review/specialists/data-migration.md @ 48c50b7acc02
roles: reviewer
---
Data migration specialist pass.

Reversibility: can the change roll back without data loss; does the rollback undo it or only no-op; would rolling back break the running code.
Data loss: dropping columns that hold data; narrowing a type that truncates values; removing tables still referenced; renaming columns without every reference; a not-null constraint on a column that still has nulls.
Locks: altering or indexing a large table without the concurrent form; several alterations that could share one lock.
Backfill: a new not-null column without a default or a backfill; a backfill that updates every row at once instead of in batches.
Indexes: duplicates of an existing index; new foreign keys without an index.
Ordering: schema and code that must ship in a set order; old code against the new schema crashing during a rolling release; no flag for the mixed period.
