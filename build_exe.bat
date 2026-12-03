@echo off
setlocal EnableExtensions
chcp 65001 >nul
cd /d "%~dp0"

set "DRY_RUN=0"
if /I "%~1"=="--dry-run" set "DRY_RUN=1"

:: Extraer caracter ESC para secuencias ANSI
for /F %%a in ('echo prompt $E ^| cmd') do set "ESC=%%a"

:: Paleta Forja (PyroStudio)
set "ACCENT=%ESC%[38;2;249;115;22m"
set "WHITE=%ESC%[1;97m"
set "MUTED=%ESC%[90m"
set "OK=%ESC%[92m"
set "WARN=%ESC%[93m"
set "ERR=%ESC%[91m"
set "RESET=%ESC%[0m"

:: Leer version desde package.json
set "APP_VERSION=unknown"
for /f "delims=" %%v in ('node -p "require('./package.json').version" 2^>nul') do set "APP_VERSION=%%v"

title PyroStudio v%APP_VERSION% - Windows Build

:: Registrar tiempo de inicio (epoch seconds)
set "START_SEC="
for /f "delims=" %%t in ('powershell -NoProfile -Command "[int][double]::Parse((Get-Date -UFormat %%s))" 2^>nul') do set "START_SEC=%%t"

:: Banner ANSI Shadow
echo.
echo   %WHITE%██████╗ ██╗   ██╗██████╗  ██████╗   %ACCENT%███████╗████████╗██╗   ██╗██████╗ ██╗ ██████╗ %RESET%
echo   %WHITE%██╔══██╗╚██╗ ██╔╝██╔══██╗██╔═══██╗  %ACCENT%██╔════╝╚══██╔══╝██║   ██║██╔══██╗██║██╔═══██╗%RESET%
echo   %WHITE%██████╔╝ ╚████╔╝ ██████╔╝██║   ██║  %ACCENT%███████╗   ██║   ██║   ██║██║  ██║██║██║   ██║%RESET%
echo   %WHITE%██╔═══╝   ╚██╔╝  ██╔══██╗██║   ██║  %ACCENT%╚════██║   ██║   ██║   ██║██║  ██║██║██║   ██║%RESET%
echo   %WHITE%██║        ██║   ██║  ██║╚██████╔╝  %ACCENT%███████║   ██║   ╚██████╔╝██████╔╝██║╚██████╔╝%RESET%
echo   %WHITE%╚═╝        ╚═╝   ╚═╝  ╚═╝ ╚═════╝   %ACCENT%╚══════╝   ╚═╝    ╚═════╝ ╚═════╝ ╚═╝ ╚═════╝ %RESET%
echo   %MUTED%────────────────────────────────────────────────────────────────────────────────────────%RESET%
echo   %WHITE%Windows Production Build%RESET%  %MUTED%•%RESET%  %ACCENT%v%APP_VERSION%%RESET%  %MUTED%•%RESET%  %MUTED%Tauri v2 + Rust Release%RESET%
echo   %MUTED%────────────────────────────────────────────────────────────────────────────────────────%RESET%
echo.

:: Verificar si PyroStudio.exe esta en ejecucion
tasklist /FI "IMAGENAME eq PyroStudio.exe" 2>nul | find /I "PyroStudio.exe" >nul
if not errorlevel 1 (
  echo   %WARN%⚠ Aviso:%RESET% %WHITE%PyroStudio.exe%RESET% esta abierto en este momento.
  echo   %MUTED%  Cierralo antes de que finalice la compilacion para poder sustituirlo.%RESET%
  echo.
)

:: Paso 1/4: Frontend
echo   %ACCENT%[1/4]%RESET% %WHITE%Verificando TypeScript y compilando frontend...%RESET%
echo   %MUTED%      pnpm run build%RESET%
echo.
if "%DRY_RUN%"=="0" (
  call pnpm run build
  if errorlevel 1 (
    set "FAIL_STEP=Paso 1/4 - pnpm run build"
    goto :error
  )
) else (
  echo   %MUTED%      [dry-run] omitido%RESET%
)

:: Paso 2/4: Tauri + Rust
echo.
echo   %ACCENT%[2/4]%RESET% %WHITE%Compilando binario nativo con assets embebidos...%RESET%
echo   %MUTED%      pnpm run tauri:build --no-bundle%RESET%
echo.
if "%DRY_RUN%"=="0" (
  call pnpm run tauri:build --no-bundle
  if errorlevel 1 (
    set "FAIL_STEP=Paso 2/4 - pnpm run tauri:build --no-bundle"
    goto :error
  )
) else (
  echo   %MUTED%      [dry-run] omitido%RESET%
)

:: Paso 3/4: Copiar ejecutable
set "SRC_EXE=src-tauri\target\release\pyro-studio.exe"
set "DST_EXE=PyroStudio.exe"

echo.
echo   %ACCENT%[3/4]%RESET% %WHITE%Desplegando ejecutable en la raiz del repositorio...%RESET%

if "%DRY_RUN%"=="1" (
  echo   %MUTED%      [dry-run] omitido%RESET%
  goto :step4
)

if not exist "%SRC_EXE%" (
  set "FAIL_STEP=Paso 3/4 - No se encontro %SRC_EXE%"
  goto :error
)

copy /Y "%SRC_EXE%" "%DST_EXE%" >nul
if errorlevel 1 (
  set "FAIL_STEP=Paso 3/4 - No se pudo sobrescribir %DST_EXE% ^(asegurate de que no este abierto^)"
  goto :error
)

:step4
:: Paso 4/4: Limpiar artefactos Rust
echo.
echo   %ACCENT%[4/4]%RESET% %WHITE%Limpiando artefactos de compilacion Rust...%RESET%
echo   %MUTED%      cargo clean --manifest-path src-tauri\Cargo.toml%RESET%
echo.
if "%DRY_RUN%"=="0" (
  cargo clean --manifest-path src-tauri\Cargo.toml
  if errorlevel 1 (
    set "FAIL_STEP=Paso 4/4 - cargo clean"
    goto :error
  )
) else (
  echo   %MUTED%      [dry-run] omitido%RESET%
)

:summary

:: Calcular tamano y duracion
set "EXE_SIZE=N/A"
for /f "delims=" %%s in ('powershell -NoProfile -Command "'{0:N2} MB' -f ((Get-Item '%DST_EXE%').Length / 1MB)" 2^>nul') do set "EXE_SIZE=%%s"

set "ELAPSED_TEXT=N/A"
if defined START_SEC (
  for /f "delims=" %%e in ('powershell -NoProfile -Command "$d = [int][double]::Parse((Get-Date -UFormat %%s)) - %START_SEC%; if ($d -ge 60) { '{0}m {1}s' -f [math]::Floor($d/60), ($d%%60) } else { '{0}s' -f $d }" 2^>nul') do set "ELAPSED_TEXT=%%e"
)

echo.
echo   %MUTED%┌──────────────────────────────────────────────────────────────────────┐%RESET%
echo   %MUTED%│%RESET%  %OK%✔ Compilacion completada con exito%RESET%                                  %MUTED%│%RESET%
echo   %MUTED%├──────────────────────────────────────────────────────────────────────┤%RESET%
echo   %MUTED%│%RESET%  %MUTED%Version:%RESET%   %WHITE%v%APP_VERSION%%RESET%
echo   %MUTED%│%RESET%  %MUTED%Salida:%RESET%    %ACCENT%%DST_EXE%%RESET%
echo   %MUTED%│%RESET%  %MUTED%Tamano:%RESET%    %WHITE%%EXE_SIZE%%RESET%
echo   %MUTED%│%RESET%  %MUTED%Duracion:%RESET%  %WHITE%%ELAPSED_TEXT%%RESET%
echo   %MUTED%└──────────────────────────────────────────────────────────────────────┘%RESET%
echo.
exit /b 0

:error
echo.
echo   %ERR%┌──────────────────────────────────────────────────────────────────────┐%RESET%
echo   %ERR%│  ✖ Error en la compilacion                                           │%RESET%
echo   %ERR%├──────────────────────────────────────────────────────────────────────┤%RESET%
echo   %ERR%│%RESET%  %WHITE%%FAIL_STEP%%RESET%
echo   %ERR%└──────────────────────────────────────────────────────────────────────┘%RESET%
echo.
exit /b 1
