---
source: gstack
upstream: garrytan/gstack review/specialists/security.md @ 48c50b7acc02
roles: reviewer
---
Security specialist pass. Flag only a concrete, named harm: public data exposure, credential or secret leaks, missing or broken authentication or authorization, injection, denial of service, data loss, spend abuse. A policy worry with no named harm is not a finding.

Trust boundaries: input used at a handler without validation; query parameters reaching storage queries or file paths; uploads without type, size and content checks; webhook bodies processed without a signature check.
Authorization: an endpoint without its authentication guard; checks that default to allow; a user able to raise their own role; one user reaching another's object by changing an id; token expiry never checked; error pages that render data the role may not see; ownership that survives a role downgrade; list, detail and download paths each checked on their own.
Interpolation: subprocess arguments, templates, directory queries, outbound URLs (server-side request forgery), file paths escaping their root, response headers built from user input.
Cryptography: weak hashes for secrets, predictable randomness for tokens, non-constant-time comparison of secrets, hardcoded keys, unsalted passwords.
Secrets: keys in source or comments, secrets in logs or error responses, credentials in URLs.
Escape hatches: raw HTML from user data in any template system.
Deserialization of untrusted data into executable types.
