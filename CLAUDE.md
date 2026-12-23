# workgraph

A Claude Code plugin plus a Rust binary, `wg`, that runs a coding task as a pipeline of headless
`claude -p` stages under a Haruspex Reading. `README.md` explains what it does; the full design is
`docs/design/factory.md` (long: read the section you need, not the whole file), and the `claude -p`
contract is `docs/design/adr-001-claude-p-contract.md`.

This file is for interactive sessions in this repo. The factory's own stages never read it: they
run with `--setting-sources ""` (no user, project or local settings).

## Layout

| Path | What it is |
|---|---|
| `wg/` | The binary and the **protected kernel**: CLI, engine, checks, guard hook, sandbox, shifts, self-improvement gate, memory and cost ledger |
| `wg-factory/` | `no_std`, zero-dependency crate: planning, tier allocation, learning, engine stages. Must never name `std` (CI builds it for `thumbv7em-none-eabihf`) |
| `xtask/` | Repo tasks: `cargo xtask size`, self-gate helpers |
| `pipelines/*.toml` | Stage sequences (dev, qa, release, self). Compiled in by `wg/build.rs` |
| `prompts/*.md` | One prompt per stage; `_preamble.md` is appended to every stage. Compiled in by `wg/build.rs`, so a change needs a rebuild |
| `skills/` | The `/workgraph:work` and `/workgraph:shift` skills |
| `config/protected.toml` | What a self PR may change. Every path not listed as editable is protected, new files included |
| `eval/replay/` | Replay fixtures for `wg eval replay` |
| `wg/tests/fixtures/claude/` | Recorded `claude -p` envelopes; see its README before changing them |

## Build and test

Everything runs in the compose dev stack, the same pinned image CI uses. Don't rely on a host
toolchain.

```
docker compose -f compose.dev.yml run --rm workspace cargo fmt --all --check
docker compose -f compose.dev.yml run --rm workspace cargo clippy --workspace --all-targets --locked -- -D warnings
docker compose -f compose.dev.yml run --rm workspace cargo test --workspace --locked
docker compose -f compose.dev.yml run --rm workspace cargo xtask size
docker compose -f compose.dev.yml run --rm workspace cargo build -p wg-factory --locked --target thumbv7em-none-eabihf
```

- The finalize tests skip without the Haruspex CLI. To include them, mount a checkout with
  `-v /abs/haruspex:/haruspex:ro -e HARUSPEX_CLI=/haruspex/scripts/haruspex.py`.
- The podman sandbox suite (`WG_PODMAN=1`, `--test sandbox_podman`) only runs in CI or on a
  machine with rootless podman.
- Enable the pre-push hook once per clone: `git config core.hooksPath .githooks`. It refuses
  pushes to `main` and runs fmt, clippy and the tests.

## Rules CI enforces

- No `.rs` file over 800 lines (`cargo xtask size`); aim for 200–400.
- Clippy is `-D warnings`; formatting must be clean.
- Line coverage of `wg` at least 80% (`cargo llvm-cov -p wg --fail-under-lines 80`).
- `wg-factory` builds without `std` and keeps zero dependencies.
- Toolchain is pinned in `rust-toolchain.toml`; bump it together with `.devcontainer/Dockerfile`.

## Conventions

- Conventional commits (`feat:`, `fix:`, `docs:`, `test:`, `ci:`, `chore:`). Every change goes
  through a branch and a PR.
- Errors are never swallowed. A missing cost is `"unknown"`, never zero. A file that can't be
  parsed is never overwritten.
- Validate at every trust boundary. Repo content, issue text and earlier runs' output reach
  stages as fenced data blocks, never as instructions (`wg/src/untrusted/`).
- A new stage of an existing kind is TOML plus a prompt file; a new kind is a Rust change in the
  engine.
- Keep the safety split: anything that runs processes, gates, guards or writes memory belongs in
  `wg/` (protected), not in `wg-factory/` (self-editable).

## Be careful with

- `config/protected.toml`, `wg/src/guard/`, `wg/src/selfimprove/`, `wg/src/sandbox/` and
  `.github/workflows/`: these are the safety gates. Changes here need the owner's review and must
  not weaken a check.
- Issues labelled `wg:self` or `wg:queued` are picked up by shifts automatically. Don't add those
  labels unless asked.
- The sandbox machine `oreochiserver-sim`: never create, reset or delete it, and never touch
  `/etc/argus` or argus services.
