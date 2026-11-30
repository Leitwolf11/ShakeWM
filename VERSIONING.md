<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# Versioning Policy

`ShakeWM` strictly adheres to [Semantic Versioning 2.0.0](https://semver.org/).

## Version Format (`MAJOR.MINOR.PATCH`)

- **Pre-`1.0.0` (`0.MINOR.PATCH`):**
  - Incrementing `MINOR` (`0.3.0` → `0.4.0`) introduces new subsystems, IPC commands, or Rhai configuration schema additions (and may refine unstable internal APIs).
  - Incrementing `PATCH` (`0.4.0` → `0.4.1`) contains strictly backwards-compatible bug fixes, security fixes, and performance improvements.
- **Post-`1.0.0` (`MAJOR.MINOR.PATCH`):**
  - `MAJOR`: Incompatible changes to the `shakectl` MessagePack IPC schema, `main.rhai` configuration contract, or CLI flags.
  - `MINOR`: Backwards-compatible feature additions.
  - `PATCH`: Backwards-compatible bug and security fixes.

## Release & Tagging Discipline

- Every release corresponds to an annotated, immutable Git tag `vX.Y.Z` protected by the `semver-tags` repository ruleset.
- Workspace crates, `flake.nix`, `packaging/arch/PKGBUILD`, and `packaging/void/template` are versioned in lockstep.
- Release artifacts (`x86_64` and `aarch64` Linux tarballs + SHA-256 checksums) are published automatically via GitHub Actions on tag push.
