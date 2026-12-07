#!/usr/bin/env bash
# Build Strata desktop installers.
#
#   scripts/package.sh                 # this machine's platform (macOS: .dmg, Linux: .deb/.rpm/.AppImage)
#   scripts/package.sh mac             # .dmg + .app   (macOS only; --universal for Intel + Apple Silicon)
#   scripts/package.sh linux           # .deb .rpm .AppImage (native on Linux, in Docker elsewhere)
#   scripts/package.sh windows         # .exe NSIS installer, cross-built in Docker (experimental)
#   scripts/package.sh all             # mac (on macOS) + linux + windows
#
# Options:
#   --universal        macOS: one .dmg for Apple Silicon and Intel (slower; needs both rust targets)
#   --arch x64|arm64   Linux: CPU of the packages (default x64). In Docker on Apple Silicon, x64 is
#                      emulated and slow; arm64 is native and fast.
#   --skip-checks      do not run typecheck/lint/tests before building
#
# Output: dist-packages/strata-<version>/  with SHA256SUMS.
# Nothing is signed, notarized, uploaded or published. See docs/packaging.md.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/apps/desktop"
VERSION="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$APP/src-tauri/tauri.conf.json" | head -1)"
OUT="$ROOT/dist-packages/strata-$VERSION"
IMAGE="strata-build:1"

TARGET=""
UNIVERSAL=0
ARCH="x64"
CHECKS=1
while [ $# -gt 0 ]; do
  case "$1" in
    mac | linux | windows | all) TARGET="$1" ;;
    --universal) UNIVERSAL=1 ;;
    --arch) ARCH="${2:-}"; shift ;;
    --skip-checks) CHECKS=0 ;;
    -h | --help) sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1 (try --help)" >&2; exit 2 ;;
  esac
  shift
done

OS="$(uname -s)"
case "$OS" in
  Darwin) HOST=mac ;;
  Linux) HOST=linux ;;
  MINGW* | MSYS* | CYGWIN*) echo "On Windows use: powershell -File scripts\\package.ps1" >&2; exit 2 ;;
  *) echo "unsupported OS: $OS" >&2; exit 2 ;;
esac
[ -z "$TARGET" ] && TARGET="$HOST"
case "$ARCH" in x64 | arm64) ;; *) echo "--arch must be x64 or arm64" >&2; exit 2 ;; esac

say() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
need() { command -v "$1" >/dev/null 2>&1 || { echo "missing: $1. $2" >&2; exit 1; }; }
sha() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

mkdir -p "$OUT"

checks() {
  [ "$CHECKS" = 1 ] || return 0
  say "Checks: typecheck, lint, tests"
  (cd "$APP" && npm run -s typecheck && npm run -s lint && npm test --silent)
  (cd "$ROOT" && cargo test --workspace --quiet)
}

npm_deps() {
  (cd "$APP" && { [ -d node_modules ] || npm ci; })
}

build_mac() {
  [ "$HOST" = mac ] || { echo "A .dmg can only be built on macOS." >&2; return 1; }
  need cargo "Install Rust: https://rustup.rs"
  need npm "Install Node.js 20 or newer."
  npm_deps
  local target
  if [ "$UNIVERSAL" = 1 ]; then
    target="universal-apple-darwin"
    rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
  else
    case "$(uname -m)" in arm64) target="aarch64-apple-darwin" ;; *) target="x86_64-apple-darwin" ;; esac
  fi
  say "macOS: .app + .dmg for $target"
  (cd "$APP" && npx tauri build --target "$target" --bundles app,dmg)
  local dir="$ROOT/target/$target/release/bundle"
  [ -d "$dir" ] || dir="$APP/src-tauri/target/$target/release/bundle"
  cp -f "$dir"/dmg/*.dmg "$OUT/"
  (cd "$dir/macos" && ditto -c -k --keepParent Strata.app "$OUT/Strata_${VERSION}_${target%%-*}.app.zip")
}

# Linux packages (and the Windows cross-build) run in a Debian container when
# not on Linux. The repository is copied in read-only; node_modules and
# target/ are built inside the container (the Mac's are for macOS).
docker_image() {
  need docker "Install Docker Desktop, or build on Linux / Windows directly."
  local platform="$1"
  say "Docker image $IMAGE ($platform)"
  docker build --platform "$platform" -t "$IMAGE-${platform#linux/}" -f "$ROOT/scripts/docker/build.Dockerfile" "$ROOT/scripts/docker"
}

docker_run() {
  local platform="$1" script="$2" tag="${platform#linux/}"
  docker run --rm --platform "$platform" \
    -v "$ROOT":/src:ro \
    -v "$OUT":/out \
    -v "strata-cargo-registry-$tag":/usr/local/cargo/registry \
    -v "strata-target-$tag":/target \
    -v "strata-xwin-cache":/root/.cache/cargo-xwin \
    -e CARGO_TARGET_DIR=/target \
    -e APPIMAGE_EXTRACT_AND_RUN=1 \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    "$IMAGE-$tag" bash -euo pipefail -c "
      rsync -a --delete --exclude node_modules --exclude target --exclude dist --exclude dist-packages \
        --exclude .git --exclude .local /src/ /work/
      cd /work/apps/desktop && npm ci --no-audit --no-fund
      $script
      chown -R \$HOST_UID:\$HOST_GID /out"
}

build_linux() {
  local bundles="deb,rpm,appimage"
  if [ "$HOST" = linux ]; then
    need cargo "Install Rust: https://rustup.rs"
    need npm "Install Node.js 20 or newer."
    local want="x86_64"; [ "$ARCH" = arm64 ] && want="aarch64"
    if [ "$(uname -m)" != "$want" ]; then
      echo "This machine is $(uname -m); building $ARCH packages here would need a cross toolchain. Use --arch matching this machine, or Docker." >&2
      return 1
    fi
    say "Linux: $bundles (native, $ARCH)"
    npm_deps
    (cd "$APP" && APPIMAGE_EXTRACT_AND_RUN=1 npx tauri build --bundles "$bundles")
    local dir="$ROOT/target/release/bundle"
    [ -d "$dir" ] || dir="$APP/src-tauri/target/release/bundle"
    cp -f "$dir"/deb/*.deb "$dir"/rpm/*.rpm "$dir"/appimage/*.AppImage "$OUT/"
  else
    local platform="linux/amd64"; [ "$ARCH" = arm64 ] && platform="linux/arm64"
    docker_image "$platform"
    say "Linux: $bundles in Docker ($platform)"
    docker_run "$platform" "
      npx tauri build --bundles $bundles
      cp -f /target/release/bundle/deb/*.deb /target/release/bundle/rpm/*.rpm /target/release/bundle/appimage/*.AppImage /out/"
  fi
}

# Windows: NSIS installer cross-compiled with cargo-xwin (Tauri calls this
# experimental). cargo-xwin downloads the MSVC CRT and Windows SDK from
# Microsoft on first use, which means accepting Microsoft's license for them.
# For an MSI, or if this fails, build natively on Windows with package.ps1.
build_windows() {
  local platform="linux/amd64"
  [ "$HOST" = mac ] && [ "$(uname -m)" = arm64 ] && platform="linux/arm64"
  docker_image "$platform"
  say "Windows: NSIS .exe, cross-built in Docker ($platform)"
  docker_run "$platform" "
      export XWIN_ACCEPT_LICENSE=1
      npx tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
      cp -f /target/x86_64-pc-windows-msvc/release/bundle/nsis/*.exe /out/"
}

checks
case "$TARGET" in
  mac) build_mac ;;
  linux) build_linux ;;
  windows) build_windows ;;
  all)
    [ "$HOST" = mac ] && build_mac
    build_linux
    build_windows
    ;;
esac

say "Checksums"
(cd "$OUT" && rm -f SHA256SUMS && sha ./* | sed 's# \./# #' > SHA256SUMS && cat SHA256SUMS)
say "Done: $OUT"
