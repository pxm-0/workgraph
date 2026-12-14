---
source: gstack
upstream: garrytan/gstack review/specialists/api-contract.md @ 48c50b7acc02
roles: reviewer
---
API contract specialist pass.

Breaking changes: fields removed from responses; changed field types; new required parameters on existing endpoints; changed methods or status codes; renamed endpoints with no alias; public endpoints that now need authentication.
Versioning: a breaking change with no version bump; deprecated endpoints with no sunset or migration note.
Errors: new endpoints with a different error shape; status codes that do not match the error; error bodies that leak internals.
Limits and paging: a new endpoint without the rate limit its siblings have; paging changed without compatibility; unbounded list responses.
Documentation drift: the API spec, readme or examples describing the old behavior.
Old clients: will clients that cannot update still work; were webhook or event payloads changed without notice.
