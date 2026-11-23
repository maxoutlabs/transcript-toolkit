## What this changes

<!-- One or two sentences, and the issue it fixes if there is one. -->

## Checked

- [ ] `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass
- [ ] If the output changed on purpose: the golden files were regenerated with `TTK_BLESS=1 cargo test` and the diff reads right
- [ ] If an agent's format is involved: a session in that format is in `crates/cli/src/demo.rs`
- [ ] No real transcripts, paths or names in the code, tests or screenshots
