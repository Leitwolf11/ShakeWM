<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

## Context & Motivation

<!-- Explain why this change is needed and what problem it solves. -->

## Changes

<!-- List concrete changes grouped by crate or subsystem. -->
-

## Architecture & Design Notes

<!-- Call out protocol changes, edge cases, fallback behavior, or performance considerations. -->

## Verification

<!-- Document exact commands run and observed results (tests, clippy, rustdoc, X11 smoke test). -->
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`
- [ ] `cargo test --workspace`
- [ ] `reuse lint` / `actionlint` / `zizmor --pedantic .github/workflows`
- [ ] All commits include a DCO `Signed-off-by` trailer (`git commit -s`)
