# Handoff: branch `signed-updates`

Goal: ember installs an update only when the owner signed it. The plan is `docs/superpowers/plans/2026-12-30-signing.md`.

The audit of 2026-12-30 (`docs/superpowers/plans/2026-12-30-no-debt.md`) is on `main` since `c02fc1c`; nothing is released.
The owner's words on size and speed: "size doesn't really matter what matters is performance".

## Done

- `src/update.rs` checks the signature, `scripts/sign-release.sh` makes it, `.github/workflows/build.yml` leaves a draft.
- The script was tried with a stand-in for GitHub: a good release, one published already, a swapped file, a wrong key.

## Next

1. **The owner makes the key**, in this folder: `minisign -G -s ~/.minisign/ember.key -p minisign.pub`. ember does not compile without
   `minisign.pub`. Then all checks, commit, GitHub's builds, and ask before the merge into `main`.
2. The owner applies at <https://signpath.org/apply>; the answers are in the signing plan. After they accept: the workflow steps there.
3. The owner says when to release. The release notes need the line about code signing.

## Open

- Never tried: an update from one signed release to the next, and the draft step on GitHub (it only runs on a tag).
- Never tried: Windows with an NVIDIA card (black console windows during "Best drafter"), AMD and Intel cards, a Mac by hand.
- The drafter search on a model that has a drafter inside was changed by reading, not run.
- With two NVIDIA cards "it fits" can be wrong (`docs/install.md`, `gpu_index`).

## Verify

As in `HANDOFF.md`, and `gh workflow run build.yml --ref signed-updates` for all three systems. `cargo test` does not rebuild
`target/debug/ember`: run `cargo build` before trying the program.
