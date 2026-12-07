# Building installers

Strata's desktop app is packaged with Tauri's bundler. Each format is built on (or for) its own platform:

| Output | Where it is built | Command |
| --- | --- | --- |
| macOS `.dmg` (+ zipped `.app`) | on a Mac | `scripts/package.sh mac` (add `--universal` for Apple Silicon + Intel in one) |
| Linux `.deb`, `.rpm`, `.AppImage` | natively on Linux, or in Docker from a Mac | `scripts/package.sh linux` (`--arch x64` default, `--arch arm64`) |
| Windows `.exe` (NSIS installer) | cross-built in Docker from a Mac or Linux (experimental) | `scripts/package.sh windows` |
| Windows `.exe` + `.msi` | natively on Windows | `powershell -ExecutionPolicy Bypass -File scripts\package.ps1` |
| everything this machine can make | | `scripts/package.sh all` |

Results go to `dist-packages/strata-<version>/` with a `SHA256SUMS` file. `dist-packages/` is git-ignored. Before building, the script runs typecheck, lint and the Rust and frontend tests; `--skip-checks` skips them.

Nothing is signed, notarized, uploaded or published by these scripts.

## On your Mac

```bash
xcode-select --install            # once, if not done
rustup update stable
cd apps/desktop && npm ci && cd ../..
scripts/package.sh mac            # Apple Silicon .dmg
scripts/package.sh mac --universal  # runs on Intel Macs too (rustup adds the targets)
scripts/package.sh linux --arch arm64   # fast: native arm64 Linux in Docker
scripts/package.sh linux                # x64 Linux: emulated in Docker, much slower (first run can take 30+ minutes)
scripts/package.sh windows              # NSIS .exe via cargo-xwin in Docker
```

Linux and Windows builds use a Debian image built from `scripts/docker/build.Dockerfile` (Rust, Node 22, WebKitGTK, clang/lld, NSIS, cargo-xwin). Your checkout is mounted read-only and copied inside, because the Mac's `node_modules` and `target/` are for macOS. Cargo downloads and build output are kept in Docker volumes (`strata-cargo-registry-*`, `strata-target-*`, `strata-xwin-cache`) so later builds are faster; remove them with `docker volume rm` when you no longer need them.

### Gatekeeper

The `.dmg` is unsigned. A copy you built yourself opens normally. A copy downloaded from elsewhere is blocked by Gatekeeper: right-click → Open, or `xattr -dr com.apple.quarantine /Applications/Strata.app`. To sign and notarize, set Tauri's variables before building (`APPLE_SIGNING_IDENTITY`, and `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` for notarization); the script passes them through to `tauri build`.

## Windows notes

- The cross-build (`package.sh windows`) is what Tauri documents as experimental. It makes only the NSIS `.exe`, not an MSI. On first use, cargo-xwin downloads the MSVC C runtime and Windows SDK from Microsoft; the script sets `XWIN_ACCEPT_LICENSE=1`, i.e. running it accepts Microsoft's license for those files.
- For an MSI, or if the cross-build fails, run `scripts\package.ps1` on Windows (Rust with the MSVC toolchain, Visual Studio Build Tools "Desktop development with C++", Node 20+).
- The `.exe` is unsigned, so SmartScreen warns on first run ("More info" → "Run anyway").
- WebView2 ships with Windows 10/11; the installer fetches it if missing.

## Linux notes

- `.deb` needs `libwebkit2gtk-4.1-0` (Debian 12+, Ubuntu 22.04+); the package declares it.
- The `.AppImage` bundles its libraries and runs on most distributions: `chmod +x Strata_*.AppImage && ./Strata_*.AppImage`.
- Saved passwords use the Secret Service (GNOME Keyring, KWallet); without one, Strata asks for passwords instead of storing them.

## All three, natively, on GitHub Actions

`ci/github-workflows/release-build.yml` builds macOS (universal), Linux x64 and Windows (NSIS + MSI) on GitHub's own runners. Copy it to `.github/workflows/`, push, then Actions → **Build installers** → **Run workflow**. It runs only when started by hand and attaches the installers to that run as artifacts; it does not create a release.

## What has been tested

- **Linux x86_64, native** (`scripts/package.sh linux --skip-checks` on Debian with WebKitGTK 4.1, 2026-12-07). It produced `Strata_0.1.0_amd64.deb` (68 MB; depends on `libwebkit2gtk-4.1-0`, `libgtk-3-0`), `Strata-0.1.0-1.x86_64.rpm` (68 MB) and `Strata_0.1.0_amd64.AppImage` (133 MB), plus `SHA256SUMS`. The AppImage was started under a virtual display and showed the Home screen.
- **Not run yet:** the macOS `.dmg` (needs a Mac), the Docker paths (no Docker daemon was available), and both Windows paths (no Windows machine; Microsoft's download servers, which cargo-xwin needs, were unreachable). `package.ps1` and the GitHub workflow have not been run either. Please report what `scripts/package.sh mac`, `linux` and `windows` print on your Mac.
