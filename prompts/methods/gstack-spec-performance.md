---
source: gstack
upstream: garrytan/gstack review/specialists/performance.md @ 48c50b7acc02
roles: reviewer
---
Performance specialist pass.

Query count: associations walked in a loop without eager loading; queries inside iteration that could be one batch; resolvers that query per field.
Indexes: new filters, sorts or foreign keys on columns without an index.
Complexity: nested loops over collections; a linear search inside a loop that a map or set would answer; string building in a loop; sorting or filtering the same large collection repeatedly.
Front end: heavy new dependencies; whole-library imports; unoptimized large assets; sequential fetches that could run together; unstable references causing re-renders; reading then writing layout in a loop.
Unbounded work: list endpoints or queries with no limit that grow with the data.
Blocking: synchronous file, network or process calls inside async handlers; sleeping on an event loop; heavy computation on the main thread.
