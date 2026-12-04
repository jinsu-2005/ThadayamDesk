# Launches ThadayamDesk (compiled Tauri v2 desktop app) with workspace-local PostgreSQL 17
# and workspace-local WebView2 profile (strictly inside d:\ThadayamDesk).
$ErrorActionPreference = "Stop"

$RepoRoot = "d:\ThadayamDesk"
$PgBin = "$RepoRoot\.tools\postgres\postgresql-17.12.0-x86_64-pc-windows-msvc\bin"
$PgData = "$RepoRoot\.tools\pgdata"
$PgLog = "$RepoRoot\.tools\pg.log"
$AppExe = "$RepoRoot\.tools\targets\main\release\thadayam-desk.exe"
$WebViewDir = "$RepoRoot\runtime-data\webview2"

# Ensure localhost PostgreSQL 17 is running on 127.0.0.1:5432
$pgListening = Get-NetTCPConnection -LocalPort 5432 -State Listen -ErrorAction SilentlyContinue
if (-not $pgListening) {
    Write-Host "Starting local PostgreSQL 17 on 127.0.0.1:5432..." -ForegroundColor Cyan
    & "$PgBin\pg_ctl.exe" -D $PgData -l $PgLog -w start
} else {
    Write-Host "Local PostgreSQL 17 already listening on 127.0.0.1:5432." -ForegroundColor Green
}

New-Item -ItemType Directory -Force -Path "$RepoRoot\runtime-data\desktop", $WebViewDir | Out-Null

$env:DATABASE_URL = "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/thadayam_main"
$env:THADAYAM_LLM_PROVIDER = "mock"
$env:THADAYAM_RUNTIME_DIR = "$RepoRoot\runtime-data\desktop"
$env:WEBVIEW2_USER_DATA_FOLDER = $WebViewDir

if (-not (Test-Path $AppExe)) {
    throw "Desktop binary not found at $AppExe. Run 'pnpm tauri build --bundles nsis' first."
}

# Clean up any stale background instance before opening a fresh window
Get-Process -Name "thadayam-desk" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

Write-Host "Launching ThadayamDesk native desktop window..." -ForegroundColor Green
Start-Process -FilePath $AppExe -WorkingDirectory $RepoRoot
