# Build Strata's Windows installers natively: NSIS .exe and MSI.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -SkipChecks
#
# Needs: Rust (rustup, MSVC toolchain), Visual Studio Build Tools with
# "Desktop development with C++", Node.js 20+. WebView2 is preinstalled on
# Windows 10/11; the installer downloads it if missing.
# Output: dist-packages\strata-<version>\ with SHA256SUMS. Nothing is signed or published.
param([switch]$SkipChecks)
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$App = Join-Path $Root "apps\desktop"
$Conf = Get-Content (Join-Path $App "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json
$Version = $Conf.version
$Out = Join-Path $Root "dist-packages\strata-$Version"
New-Item -ItemType Directory -Force -Path $Out | Out-Null

foreach ($tool in "cargo", "npm") {
  if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "missing: $tool" }
}

Push-Location $App
try {
  if (-not (Test-Path node_modules)) { npm ci; if ($LASTEXITCODE) { throw "npm ci failed" } }
  if (-not $SkipChecks) {
    Write-Host "==> Checks: typecheck, lint, tests"
    npm run -s typecheck; if ($LASTEXITCODE) { throw "typecheck failed" }
    npm run -s lint; if ($LASTEXITCODE) { throw "lint failed" }
    npm test --silent; if ($LASTEXITCODE) { throw "tests failed" }
  }
  Write-Host "==> Windows: NSIS .exe + MSI"
  npx tauri build --bundles nsis,msi
  if ($LASTEXITCODE) { throw "tauri build failed" }
} finally { Pop-Location }

$Bundle = Join-Path $App "src-tauri\target\release\bundle"
Copy-Item (Join-Path $Bundle "nsis\*.exe") $Out -Force
Copy-Item (Join-Path $Bundle "msi\*.msi") $Out -Force

Push-Location $Out
try {
  Get-ChildItem -File | Where-Object Name -ne "SHA256SUMS" |
    ForEach-Object { "{0}  {1}" -f (Get-FileHash $_.Name -Algorithm SHA256).Hash.ToLower(), $_.Name } |
    Set-Content -Encoding ascii SHA256SUMS
  Get-Content SHA256SUMS
} finally { Pop-Location }
Write-Host "==> Done: $Out"
