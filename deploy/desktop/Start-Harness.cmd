@echo off
setlocal
set "NODE_OPTIONS="
set "NODE_PATH="
"%~dp0app\resources\runtime\primary-runtime\dependencies\node\bin\node.exe" "%~dp0start.mjs" %*
if errorlevel 1 (
  if "%~1"=="" pause
  exit /b 1
)
exit /b 0
