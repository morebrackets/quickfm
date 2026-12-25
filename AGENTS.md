# QuickFM Agent Guidelines

## Git & GitHub Workflow

- **Always push fixes to GitHub (`origin/main`):** After implementing and verifying any fix or change in this repository, commit the changes and push to `origin/main` rather than leaving completed work only in the local working tree (unless the user explicitly asks not to commit or push).
- **Verify before pushing:** Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, and `cargo test --workspace --all-features` before committing.
- **Releases:** Only bump versions or push `v*` tags (which trigger `.github/workflows/release.yml`) when asked to cut a release; routine fixes go directly to `main`.
