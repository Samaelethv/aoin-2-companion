@echo off
rem Compile AION 2 Companion (toolchain Rust GNU + MinGW WinLibs installe par winget)
set "MINGW=%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.MSVCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin"
set "PATH=%MINGW%;%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
cargo build --release || exit /b 1
copy /y target\release\aion2_companion.exe "AION2-Companion.exe" >nul
echo OK : AION2-Companion.exe
