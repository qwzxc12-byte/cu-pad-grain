@echo off
setlocal DisableDelayedExpansion
set "app=%~dp0cu-pad-grain-0.4.23.exe"
if not exist "%app%" (
  echo Missing cu-pad-grain-0.4.23.exe next to this launcher. 1>&2
  exit /b 1
)
if "%~1"=="" goto gui
"%app%" train %*
exit /b %errorlevel%
:gui
"%app%" --training
exit /b %errorlevel%
