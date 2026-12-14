---
source: pstack
upstream: cursor/plugins pstack/skills/principle-subtract-before-you-add/SKILL.md @ 0a7e681e52d4
roles: worker, fixer
---
Remove complexity first, then build. Default to subtraction.

- Delete dead code, collapse one-caller wrappers and drop redundant validation before introducing a new shape.
- Get to the minimum that works before polishing it.
- Design for observed usage, not speculative edge cases.
- Add no validator, parser or guard beyond what the requirement demands.
- Leave the code slightly simpler behind the same or a smaller interface than you found it.
