@echo off
rem Tao dist\DevQNTerm.exe chay doc lap, khong can cai .NET. Can .NET SDK 10 de build.
cd /d "%~dp0"
dotnet publish src\DevQNTerm -c Release -r win-x64 --self-contained -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:DebugType=none -o dist || exit /b 1
del /q dist\*.xml 2>nul
echo Xong: %~dp0dist\DevQNTerm.exe
