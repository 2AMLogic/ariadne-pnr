#!/usr/bin/env bash
# Build ariadne-wasm (wasm32-wasip1, pure std Rust) and stage static site assets
# into site/dist/ for local preview and Cloudflare Pages / static hosting.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SITE_SRC="${REPO_ROOT}/site"
SITE_DIST="${SITE_SRC}/dist"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
WASM_TRIPLE="wasm32-wasip1"

echo "[build-site] compiling ariadne-wasm (${WASM_TRIPLE} --release)..."
RUSTFLAGS="${RUSTFLAGS:--C strip=symbols -C opt-level=s}" \
  cargo build \
    --manifest-path "${REPO_ROOT}/Cargo.toml" \
    -p ariadne-wasm \
    --target "${WASM_TRIPLE}" \
    --release

WASM_BIN="${TARGET_DIR}/${WASM_TRIPLE}/release/ariadne-wasm.wasm"
if [[ ! -f "${WASM_BIN}" ]]; then
  echo "[build-site] error: expected WASM binary not found at ${WASM_BIN}" >&2
  exit 1
fi

rm -rf "${SITE_DIST}"
mkdir -p "${SITE_DIST}/assets/wasm" "${SITE_DIST}/assets/brand"

cp "${SITE_SRC}/index.html" "${SITE_DIST}/index.html"
cp "${SITE_SRC}/404.html" "${SITE_DIST}/404.html"
cp "${SITE_SRC}/favicon.svg" "${SITE_DIST}/favicon.svg"
cp "${SITE_SRC}/assets/styles.css" "${SITE_DIST}/assets/styles.css"
cp "${SITE_SRC}/assets/workbench.js" "${SITE_DIST}/assets/workbench.js"
cp "${SITE_SRC}/assets/workbench-worker.js" "${SITE_DIST}/assets/workbench-worker.js"
cp "${SITE_SRC}/assets/brand/"*.webp "${SITE_DIST}/assets/brand/"
cp "${WASM_BIN}" "${SITE_DIST}/assets/wasm/ariadne-wasm.wasm"

WASM_BYTES="$(wc -c < "${SITE_DIST}/assets/wasm/ariadne-wasm.wasm" | tr -d ' ')"
echo "[build-site] staged ${SITE_DIST} (ariadne-wasm.wasm: ${WASM_BYTES} bytes)"
