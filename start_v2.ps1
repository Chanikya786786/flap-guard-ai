# FlapGuard v2.0 Single-Command Local Launcher (Web PWA + FastAPI API on http://127.0.0.1:8000)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

Write-Host "=== 1. Ensuring v2/web production bundle exists ==="
if (-not (Test-Path "$root\v2\web\dist\index.html")) {
    Push-Location "$root\v2\web"
    npm run build
    Pop-Location
}

Write-Host "=== 2. Running Alembic migrations ==="
Push-Location "$root\v2\backend"
.\.venv\Scripts\python.exe -m alembic upgrade head
Pop-Location

Write-Host "=== 3. Starting single-origin FlapGuard v2 on http://127.0.0.1:8000 ==="
$pids = (Get-NetTCPConnection -LocalPort 8000 -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty OwningProcess -Unique)
foreach ($p in $pids) { Stop-Process -Id $p -Force -ErrorAction SilentlyContinue }
Start-Process powershell -ArgumentList "-NoExit", "-Command", "cd '$root\v2\backend'; .\.venv\Scripts\uvicorn.exe app.main:app --host 127.0.0.1 --port 8000"

for ($i = 1; $i -le 20; $i++) {
    if ((curl.exe -s -o NUL -w "%{http_code}" "http://127.0.0.1:8000/api/v2/health") -eq "200") { break }
    Start-Sleep -Seconds 1
}

$devices = (adb devices 2>$null) -match "\tdevice$"
if ($devices) {
    adb reverse tcp:8000 tcp:8000 | Out-Null
    Write-Host "Android USB tunnel active: adb reverse tcp:8000 -> tcp:8000"
}

Write-Host "`nFlapGuard v2.0 is live at: http://127.0.0.1:8000"
Start-Process "http://127.0.0.1:8000"
