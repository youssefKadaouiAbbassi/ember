# Handoff: branch `no-debt`

Goal: the audit of 2026-12-30 (`docs/superpowers/plans/2026-12-30-no-debt.md`): 21 bugs, better packages, speed, less debt.
The owner's words on size and speed: "size doesn't really matter what matters is performance".

## Done

- All six steps of the plan, one commit per step. What turned out differently is in the plan under "What came of it".
- `docs/code-signing.md` (who signs, what ember sends to whom) and the signing plan
  `docs/superpowers/plans/2026-12-30-signing.md`.

## Next

1. The owner says when to merge into `main` and when to release. Nothing is merged or released.
2. Signing Windows: the owner applies at <https://signpath.org/apply>; the answers are in the signing plan. The policy page must be
   on `main` before that. After they accept: the workflow steps in the same file.
3. Signing updates with minisign: the check in `src/update.rs`, and a script that signs a release. Open: who holds the key.
4. The release notes need the line about code signing (see the signing plan).

## Open

- Never tried: Windows with an NVIDIA card (bug 10: black console windows during "Best drafter"), AMD and Intel cards, a Mac by hand.
- The drafter search on a model that has a drafter inside was changed by reading, not run.
- With two NVIDIA cards "it fits" can be wrong (`docs/install.md`, `gpu_index`).

## Verify (`export PATH="$HOME/.cargo/bin:$PATH"` first)

    cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test && cargo deny check
    cargo xwin clippy --target x86_64-pc-windows-msvc --all-features -- -D warnings
    scripts/snaps.sh                                  # every screen to target/snaps/
    gh workflow run build.yml --ref no-debt           # all three systems, with a real install on Windows

`cargo test` does not rebuild `target/debug/ember`: run `cargo build` before trying the program. A push that changes
`.github/workflows` needs SSH.
