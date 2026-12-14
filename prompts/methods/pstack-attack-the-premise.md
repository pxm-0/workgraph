---
source: pstack
upstream: cursor/plugins pstack/skills/principle-attack-the-premise/SKILL.md @ 0a7e681e52d4
roles: fixer
---
When an earlier fix round already failed on the same problem, suspect the premise the fixes shared, not the fixes.

- Write the premise down: the one sentence every failed fix assumed.
- Test it before the next fix. Find an observation that would come out differently if the premise were false, and make it.
- Look at how the failures are distributed, not only at how large they are.
- If the evidence contradicts the premise, look for what the failures share that it did not predict, and change what causes it instead of adding a mechanism that cleans up after it.
