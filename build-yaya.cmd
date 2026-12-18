@echo off
setlocal
cd /d E:\zapfast\natizap-all
if errorlevel 1 goto :fail
set "PATH=%PATH:C:\msys64\usr\bin;=%"
set "PATH=%PATH:C:\msys64\usr\bin=%"
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 goto :fail
set PATH=%PATH%;C:\msys64\usr\bin
echo link.exe used:
where link
echo sh.exe used:
where sh
cargo run -p natizap %*
goto :end
:fail
echo Setup failed - check the paths at the top of this file.
:end
pause
endlocal
