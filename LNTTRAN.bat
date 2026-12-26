@echo off
set EXE=%~dp0rust-screen-translator\target\release\LNTTRAN.exe
if not exist "%EXE%" (
  pushd "%~dp0rust-screen-translator"
  cargo build --release
  popd
)
if exist "%EXE%" (
  start "" "%EXE%"
) else (
  echo [ERROR] Chua tim thay file LNTTRAN.exe
  pause
)
