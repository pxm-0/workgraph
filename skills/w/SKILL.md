---
name: w
description: Turn workgraph w-mode on or off for the current repo. While it is on, coding prompts in this repo run through /workgraph:work without typing it. Only when the user types /workgraph:w.
disable-model-invocation: true
argument-hint: "[on | off | status]"
---

w-mode is per repo and kept in `~/.workgraph/wmode.json`. Run this from the current directory,
with the argument the user gave: `on`, `off` or `status`, or `toggle` when they gave none.

```
python3 "${CLAUDE_PLUGIN_ROOT}/hooks/wmode.py" <on | off | toggle | status>
```

It prints one JSON line. Tell the user in one line what it says:

- `wmode` is `on`: "w-mode is on for `<repo>`. Coding prompts here now run through workgraph;
  start a prompt with `raw:` to skip it once, or `/workgraph:w off` to stop."
- `wmode` is `off`: "w-mode is off for `<repo>`. Claude Code works as usual here."
- `status` also lists `onElsewhere`, the other repos where it is on. Name them if any.
- `error`: show it as it is and stop. Never edit or delete `~/.workgraph/wmode.json` yourself.

Turning w-mode on does not install or check `wg`. The first prompt it routes goes through
`/workgraph:work`, which does that (its sections 1 and 2) and asks the owner as usual.
