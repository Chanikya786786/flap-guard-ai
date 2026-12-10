# FlapGuard Final-Year Viva Demo Launcher (Laptop Terminal + Android USB)
# Usage:  .\START_DEMO.ps1

$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $RepoRoot

Write-Host ""
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "   FLAPGUARD - LOCAL VIVA DEMO LAUNCHER (LAPTOP + USB)      " -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan

# 1. Sync built React Web App into backend static_web so http://127.0.0.1:8000 serves full UI
$WebDist = Join-Path $RepoRoot "v2\web\dist"
$StaticWeb = Join-Path $RepoRoot "v2\backend\static_web"

if (-not (Test-Path (Join-Path $WebDist "index.html"))) {
    Write-Host "[1/4] Building Web UI..." -ForegroundColor Yellow
    Push-Location (Join-Path $RepoRoot "v2\web")
    npm run build
    if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Web UI build failed." }
    Pop-Location
}

Write-Host "[1/4] Syncing Web UI to local server..." -ForegroundColor Green
if (Test-Path $StaticWeb) { Remove-Item $StaticWeb -Recurse -Force }
Copy-Item $WebDist $StaticWeb -Recurse -Force

# 2. Bridge Android Phone over USB cable (no Wi-Fi needed)
Write-Host "[2/4] Checking Android phone on USB..." -ForegroundColor Green
$adbCmd = Get-Command adb -ErrorAction SilentlyContinue
if ($adbCmd) {
    $devices = (adb devices) -match "\tdevice$"
    if ($devices) {
        adb reverse tcp:8000 tcp:8000 | Out-Null
        Write-Host "      USB phone connected & bridged: http://127.0.0.1:8000 -> Laptop" -ForegroundColor Green
    } else {
        Write-Host "      No USB phone detected yet. Plug in phone (USB Debugging ON) and re-run if needed." -ForegroundColor Yellow
    }
} else {
    Write-Host "      adb not found in PATH (Laptop browser demo still works fine)." -ForegroundColor Yellow
}

# 3. Ensure local SQLite schema is up to date
Write-Host "[3/4] Checking local database..." -ForegroundColor Green
Push-Location (Join-Path $RepoRoot "v2\backend")
.\.venv\Scripts\alembic.exe upgrade head
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "Database migration failed." }

# 4. Print clear demo instructions & launch browser + live server
Write-Host ""
Write-Host "------------------------------------------------------------" -ForegroundColor Cyan
Write-Host " READY FOR DEMO:" -ForegroundColor White
Write-Host "  1. Laptop Browser : http://127.0.0.1:8000 (opening now)" -ForegroundColor White
Write-Host "  2. Android Phone  : Open FlapGuard -> Switch Server -> tap 'Laptop USB'" -ForegroundColor White
Write-Host "  3. Cloud Backup   : https://flapguard.onrender.com (no USB needed)" -ForegroundColor White
Write-Host "  4. Press Ctrl+C in this window when your demo is finished." -ForegroundColor Gray
Write-Host "------------------------------------------------------------" -ForegroundColor Cyan
Write-Host ""

Start-Process powershell -WindowStyle Hidden -ArgumentList "-Command", "Start-Sleep -Seconds 2; Start-Process 'http://127.0.0.1:8000'"

Write-Host "[4/4] Starting FlapGuard Local Server (live requests appear below)..." -ForegroundColor Green
.\.venv\Scripts\uvicorn.exe app.main:app --host 127.0.0.1 --port 8000
Pop-Location
