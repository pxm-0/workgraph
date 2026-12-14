---
source: gstack
upstream: garrytan/gstack qa/SKILL.md @ 48c50b7acc02
roles: qa-explorer
---
Write a short charter for each behavior before probing it: the contract, the risk, the entry point, the inputs and what ends the probe.

Probe one interaction at a time.
1. First demonstrate success: the output and its lasting effects. A failure probe means nothing until the happy path is shown to work.
2. For each documented input rule, use a probe that breaks only that rule and satisfies every other one, so a failure points at one cause.
3. Cover the paths happy tests miss: empty, maximal and malformed input, repeated and concurrent calls, interruption and retry, and recovery after a failure.
4. Replay the exact failing input from the same starting state before you report it. A failure that does not replay is not a finding.

Separate environment failures and unclear contracts from defects: neither is a finding against the code.

Classify each finding by severity, and give critical and high findings first. Report what you could not cover as limits, not as passes.
