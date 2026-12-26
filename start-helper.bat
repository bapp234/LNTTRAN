@echo off
set EXE=%~dp0helper\target\release\sub-translator-helper.exe
if not exist "%EXE%" (
  pushd "%~dp0helper"
  cargo build --release
  popd
)
if exist "%EXE%" (
  start "" "%EXE%"
)
