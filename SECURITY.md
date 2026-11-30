<!--
SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
SPDX-License-Identifier: BSD-2-Clause OR ISC
-->

# Security Policy

## Supported Versions

Security fixes are backported only to the latest minor release series on `main`:

| Version | Supported |
| --- | --- |
| `0.4.x` (latest) | Yes |
| `< 0.4.0` | No |

## Threat Model Notes

- **Unsandboxed Rhai configuration (`main.rhai` & `shakectl dispatch`):** Rhai intentionally runs without a sandbox so users have full scripting power over their own X11 session. Do **not** run untrusted Rhai scripts or expose the `ShakeWM` Unix domain socket (`$XDG_RUNTIME_DIR/shakewm-*.sock`) to untrusted users.
- **IPC socket permissions:** The IPC socket resides in `$XDG_RUNTIME_DIR` (mode `0700` per-user directory) and enforces a 1 MiB maximum MessagePack frame size, non-blocking `calloop` I/O, and a 2-second client timeout.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report privately via [GitHub Security Advisories](https://github.com/Leitwolf11/ShakeWM/security/advisories/new). Include:
1. Affected `ShakeWM` version (`shakewm --version`).
2. Reproduction steps or minimal proof-of-concept.
3. Impact assessment and any suggested mitigation.

We aim to acknowledge reports within 72 hours and publish a coordinated fix and advisory as soon as a patch is verified.
