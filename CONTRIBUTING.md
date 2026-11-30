<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# Contributing to ShakeWM

## Developer Certificate of Origin (DCO)

Every commit **must** include a `Signed-off-by` trailer certifying the [Developer Certificate of Origin 1.1](https://developercertificate.org/):

```bash
git commit -s -m "feat(layout): add spiral dwindle ratio"
```

## Licensing & REUSE / SPDX

ShakeWM is dual-licensed under **`BSD-2-Clause OR ISC`**, copyright **`ShakeWM's Contributors`**.

Every source file must include SPDX headers passing `reuse lint`:

```rust
// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC
```

## Branch Workflow (Git Town)

Direct pushes to `main` are blocked by repository rulesets. Use [Git Town](https://www.git-town.com/) (configured via [git-town.toml](git-town.toml)) to keep history linear and ship via Pull Requests:

```bash
git town hack feat/my-feature   # Create a feature branch from main
git commit -s -m "feat: ..."    # Always sign commits (DCO)
git town sync                   # Rebase onto latest main
git town propose                # Open a Pull Request on GitHub
git town ship                   # Merge via GitHub API once CI is green
```

## Versioning

ShakeWM strictly follows [Semantic Versioning 2.0.0](https://semver.org/). See [docs/ROADMAP.md](docs/ROADMAP.md) for planned releases.

## Quality Checks

Before opening a pull request, run:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace
reuse lint
actionlint
zizmor .github/workflows
```
