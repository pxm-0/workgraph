#!/usr/bin/env python3
"""w-mode: turn workgraph on or off for a repo.

While w-mode is on for a repo, the UserPromptSubmit hook tells Claude to run coding prompts in
that repo through /workgraph:work. Off, Claude Code behaves as usual.

    wmode.py hook                  # UserPromptSubmit hook: reads the hook JSON on stdin
    wmode.py on | off | toggle     # for the repo at the current directory
    wmode.py status

Every command but `hook` prints one JSON line. State is one file,
~/.workgraph/wmode.json ({"version": 1, "repos": {"<abs repo root>": true}}). A file that can't
be parsed is never overwritten. The hook never blocks a prompt: on any error it prints nothing.
"""

import json
import os
import subprocess
import sys
import tempfile

VERSION = 1
BYPASS = "raw:"


def state_path():
    return os.path.join(os.path.expanduser("~"), ".workgraph", "wmode.json")


def repo_root(cwd):
    try:
        out = subprocess.run(
            ["git", "-C", cwd, "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    root = out.stdout.strip()
    return os.path.realpath(root) if out.returncode == 0 and root else None


def load(path):
    """The repos map; {} when there is no file. Raises ValueError on a file it can't trust."""
    try:
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
    except FileNotFoundError:
        return {}
    except (OSError, json.JSONDecodeError) as e:
        raise ValueError(f"{path} can't be read ({e}); fix or remove it by hand") from e
    if not isinstance(data, dict):
        data = {}
    repos = data.get("repos")
    if data.get("version") != VERSION or not isinstance(repos, dict):
        raise ValueError(f"{path} is not a version {VERSION} w-mode file; fix or remove it by hand")
    return {k: v for k, v in repos.items() if v is True}


def save(path, repos):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".wmode.", suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump({"version": VERSION, "repos": dict(sorted(repos.items()))}, f, indent=2)
            f.write("\n")
        os.replace(tmp, path)
    except BaseException:
        os.unlink(tmp)
        raise


def context(root, plugin_root):
    skill = os.path.join(plugin_root or "${CLAUDE_PLUGIN_ROOT}", "skills", "work", "SKILL.md")
    return (
        f"workgraph w-mode is ON for {root}. The owner turned it on with /workgraph:w, which "
        "counts as typing /workgraph:work before each prompt in this repo.\n"
        "- If this prompt asks for a change to this repo's code, tests or config, run it through "
        f"workgraph: Read {skill} and follow it, with the prompt as the task.\n"
        "- If it is a question, an explanation, a review or conversation, answer normally.\n"
        "Say in one line which of the two you chose before you start. The owner can skip "
        f"w-mode for one prompt by starting it with `{BYPASS}`, or turn it off with "
        "/workgraph:w off."
    )


def hook(stdin, env):
    """The text to add to the prompt's context, or '' to stay out of the way."""
    if env.get("WG_AGENT"):
        return ""  # a factory stage: never route a stage's own work back into workgraph
    try:
        event = json.loads(stdin)
        prompt = event.get("prompt") or ""
        cwd = event.get("cwd") or os.getcwd()
    except (json.JSONDecodeError, AttributeError):
        return ""
    stripped = prompt.lstrip()
    if not stripped or stripped.startswith("/") or stripped.startswith(BYPASS):
        return ""
    root = repo_root(cwd)
    if root is None:
        return ""
    try:
        on = load(state_path()).get(root, False)
    except ValueError:
        return ""
    return context(root, env.get("CLAUDE_PLUGIN_ROOT")) if on else ""


def command(cmd, cwd):
    """One JSON-able dict for on, off, toggle and status."""
    root = repo_root(cwd)
    if root is None:
        return {"error": "w-mode is per repo: run it inside a git repo"}
    path = state_path()
    try:
        repos = load(path)
    except ValueError as e:
        return {"error": str(e)}
    was = repos.get(root, False)
    if cmd == "status":
        return {"repo": root, "wmode": "on" if was else "off", "onElsewhere": sorted(set(repos) - {root})}
    now = {"on": True, "off": False, "toggle": not was}[cmd]
    if now != was:
        if now:
            repos[root] = True
        else:
            repos.pop(root, None)
        save(path, repos)
    return {"repo": root, "wmode": "on" if now else "off", "changed": now != was}


def main(argv):
    cmd = argv[1] if len(argv) > 1 else "status"
    if cmd == "hook":
        try:
            out = hook(sys.stdin.read(), os.environ)
        except Exception:  # the hook must never block a prompt
            out = ""
        if out:
            print(out)
        return 0
    if cmd not in ("on", "off", "toggle", "status"):
        print(json.dumps({"error": "usage: wmode.py hook | on | off | toggle | status"}))
        return 2
    result = command(cmd, os.getcwd())
    print(json.dumps(result))
    return 2 if "error" in result else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
