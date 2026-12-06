#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
# SPDX-License-Identifier: BSD-2-Clause OR ISC

# Renders Arch PKGBUILD and Void XBPS template with a verified SHA-256 checksum
# for a given ShakeWM SemVer release tag (without leading 'v').
#
# Usage: ./packaging/render-templates.sh <version> <sha256> [out_dir]

set -euo pipefail

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "Usage: $0 <version> <sha256> [out_dir]" >&2
  exit 2
fi

VERSION="$1"
SHA256="$2"
OUT_DIR="${3:-dist/packaging}"

if ! [[ "$SHA256" =~ ^[0-9a-f]{64}$ ]]; then
  echo "Error: checksum must be a 64-character lowercase hex SHA-256 digest" >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "${OUT_DIR}/arch" "${OUT_DIR}/void"

sed -E \
  -e "s/^pkgver=.*/pkgver=${VERSION}/" \
  -e "s/^sha256sums=\('.*'\)/sha256sums=('${SHA256}')/" \
  "${SCRIPT_DIR}/arch/PKGBUILD" > "${OUT_DIR}/arch/PKGBUILD"

sed -E \
  -e "s/^version=.*/version=${VERSION}/" \
  -e "s/^checksum=.*/checksum=${SHA256}/" \
  "${SCRIPT_DIR}/void/template" > "${OUT_DIR}/void/template"

echo "Rendered Arch PKGBUILD and Void template for v${VERSION} (${SHA256}) into ${OUT_DIR}"
