---
source: gstack
upstream: garrytan/gstack review/specialists/cross-cutting.md @ 48c50b7acc02
roles: reviewer
---
Cross-cutting defensive pass for a large change. This is not a checklist: look for what the narrower passes miss, as a reliability engineer, a security auditor and a careful tester at once.

Stress the happy path: ten times the load; two requests on the same resource at once; a slow store; a dependency that answers with something malformed.
Silent failures: errors caught and only logged; work that can stop halfway (three of five items written, then a crash); state left inconsistent when a step fails; background work that fails with no alert.
Trust assumptions: validation done on the client but not the server; internal endpoints with no authentication because only our code calls them; configuration assumed present and never checked; paths or URLs built from input without normalizing.
Edges: the largest possible input; zero items, empty strings, nulls; the very first run with no data; the same action twice within a moment.
Seams: issues that span categories (a slow path that is also an exposure), and issues where two systems meet.
