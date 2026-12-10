# Launches ThadayamDesk (compiled Tauri v2 desktop app) with workspace-local PostgreSQL 17,
# local Ollama (auto-linked to D:\OLLAMA\models when present, or app-local ollama-models),
# and workspace-local WebView2 profile (strictly inside d:\ThadayamDesk).
$ErrorActionPreference = "Stop"

$RepoRoot = "d:\ThadayamDesk"
$PgBin = "$RepoRoot\.tools\postgres\postgresql-17.12.0-x86_64-pc-windows-msvc\bin"
$PgData = "$RepoRoot\.tools\pgdata"
$PgLog = "$RepoRoot\.tools\pg.log"
$AppExe = "$RepoRoot\.tools\targets\main\release\thadayam-desk.exe"
$WebViewDir = "$RepoRoot\runtime-data\webview2"
$DesktopRuntimeDir = "$RepoRoot\runtime-data\desktop"

# 1. Ensure localhost PostgreSQL 17 is running on 127.0.0.1:5432
$pgListening = Get-NetTCPConnection -LocalPort 5432 -State Listen -ErrorAction SilentlyContinue
if (-not $pgListening) {
    Write-Host "Starting local PostgreSQL 17 on 127.0.0.1:5432..." -ForegroundColor Cyan
    & "$PgBin\pg_ctl.exe" -D $PgData -l $PgLog -w start
} else {
    Write-Host "Local PostgreSQL 17 already listening on 127.0.0.1:5432." -ForegroundColor Green
}

New-Item -ItemType Directory -Force -Path $DesktopRuntimeDir, $WebViewDir | Out-Null

# 2. Configure & auto-start Local Ollama on 127.0.0.1:11434 if installed
if (-not $env:OLLAMA_MODELS -or [string]::IsNullOrWhiteSpace($env:OLLAMA_MODELS)) {
    if (Test-Path "D:\OLLAMA\models") {
        $env:OLLAMA_MODELS = "D:\OLLAMA\models"
    } else {
        $env:OLLAMA_MODELS = "$DesktopRuntimeDir\ollama-models"
        New-Item -ItemType Directory -Force -Path $env:OLLAMA_MODELS | Out-Null
    }
}
$env:OLLAMA_HOST = "127.0.0.1:11434"

$ollamaListening = Get-NetTCPConnection -LocalPort 11434 -State Listen -ErrorAction SilentlyContinue
if (-not $ollamaListening) {
    $ollamaCmd = Get-Command ollama -ErrorAction SilentlyContinue
    $ollamaExe = if ($ollamaCmd) {
        $ollamaCmd.Source
    } elseif (Test-Path "$env:LOCALAPPDATA\Programs\Ollama\ollama.exe") {
        "$env:LOCALAPPDATA\Programs\Ollama\ollama.exe"
    } else {
        $null
    }

    if ($ollamaExe) {
        Write-Host "Starting local Ollama server (OLLAMA_MODELS=$($env:OLLAMA_MODELS)) on 127.0.0.1:11434..." -ForegroundColor Cyan
        Start-Process -FilePath $ollamaExe -ArgumentList "serve" -WindowStyle Hidden
        for ($i = 0; $i -lt 20; $i++) {
            Start-Sleep -Milliseconds 250
            if (Get-NetTCPConnection -LocalPort 11434 -State Listen -ErrorAction SilentlyContinue) {
                break
            }
        }
    } else {
        Write-Host "Ollama not installed yet; you can link Ollama or configure Google AI Studio inside AI Engine Settings." -ForegroundColor Yellow
    }
} else {
    Write-Host "Local Ollama already listening on 127.0.0.1:11434 (OLLAMA_MODELS=$($env:OLLAMA_MODELS))." -ForegroundColor Green
}

$env:DATABASE_URL = "postgres://postgres:thadayam_local_dev@127.0.0.1:5432/thadayam_main"
if (-not $env:THADAYAM_LLM_PROVIDER) {
    $env:THADAYAM_LLM_PROVIDER = "ollama"
}
$env:THADAYAM_RUNTIME_DIR = $DesktopRuntimeDir
$env:WEBVIEW2_USER_DATA_FOLDER = $WebViewDir

if (-not (Test-Path $AppExe)) {
    throw "Desktop binary not found at $AppExe. Run 'pnpm tauri build --no-bundle' first."
}

# Clean up any stale background instance before opening a fresh window
Get-Process -Name "thadayam-desk" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

Write-Host "Launching ThadayamDesk native desktop window..." -ForegroundColor Green
Start-Process -FilePath $AppExe -WorkingDirectory $RepoRoot
