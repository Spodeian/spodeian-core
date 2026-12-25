# Contributing & Contributor Agreement

Thank you for contributing to this Spodeian project (`Copyright 2026 Liam (https://github.com/Spodeian)`).

## Branching & Pull Requests

- Target the `dev` branch for all pull requests (`main` is reserved for reviewed releases).
- Ensure formatting (`cargo fmt --check`), lints (`cargo clippy --workspace --all-targets -- -D warnings`), docs (`RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace`), and tests (`cargo test --workspace`) pass before opening a PR.

## Checks

Checks run on your machine; GitHub Actions repeats them on `main` only.

```bash
git config core.hooksPath .githooks   # once per clone: blocks a push of unchecked commits to main
bash tools/local-ci.sh --quick        # before merging into dev: leaves out the slow checks
bash tools/merge.sh <PR>              # the only way to merge into dev
bash tools/local-ci.sh                # everything; records the result that lets HEAD reach main
bash tools/release.sh                 # merges dev into main once everything passes
```

## Licensing of contributions

This repository is licensed under `MIT OR Apache-2.0`.

1. **Inbound equals outbound:** unless you state otherwise, any contribution you intentionally submit for inclusion, as defined in the Apache-2.0 license, is dual licensed `MIT OR Apache-2.0`, without additional terms.
2. **Originality & Authority (DCO):** you represent that each contribution is your original creation (or that you hold sufficient rights to license it this way) and that you are legally entitled to submit it. Include `Signed-off-by: Name <email>` in commit messages when applicable.
