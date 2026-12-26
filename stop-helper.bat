@echo off
powershell -NoProfile -Command "try { Invoke-RestMethod -Uri 'http://127.0.0.1:47891/shutdown' -Method Post -TimeoutSec 2 | Out-Null } catch {}"
taskkill /F /IM sub-translator-helper.exe >nul 2>&1
