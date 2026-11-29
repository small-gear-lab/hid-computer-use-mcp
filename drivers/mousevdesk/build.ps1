# Builds mousevdesk.sys with the compiler and linker from Visual Studio and the headers and libraries
# of the Windows Driver Kit (no MSBuild kernel-mode toolset needed). Run it from a normal PowerShell:
#
#   pwsh -NoProfile -File build.ps1
#
# Output goes to .\out. The driver is not signed here; see install.ps1.
$ErrorActionPreference = 'Stop'
$kmdf = '1.33'
$kits = 'C:\Program Files (x86)\Windows Kits\10'
$ver = (Get-ChildItem "$kits\Include" -Directory | Where-Object { Test-Path "$($_.FullName)\km\ntddk.h" } |
        Sort-Object Name | Select-Object -Last 1).Name
if (-not $ver) { throw 'No Windows Driver Kit headers found (Include\<version>\km).' }

$vswhere = 'C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'Visual Studio with the C++ tools was not found.' }
$msvc = (Get-ChildItem "$vs\VC\Tools\MSVC" -Directory | Sort-Object Name | Select-Object -Last 1).FullName
$cl = "$msvc\bin\Hostx64\x64\cl.exe"
$link = "$msvc\bin\Hostx64\x64\link.exe"

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $here 'out'
New-Item -ItemType Directory -Force $out | Out-Null

$inc = @("$kits\Include\$ver\km", "$kits\Include\$ver\km\crt", "$kits\Include\$ver\shared", "$kits\Include\wdf\kmdf\$kmdf")
$lib = @("$kits\Lib\$ver\km\x64", "$kits\Lib\wdf\kmdf\x64\$kmdf")

$clArgs = @('/nologo', '/c', '/kernel', '/W4', '/WX', '/wd4324', '/GS-', '/Gz', '/Zi', '/O2', '/Zp8',
    '/D_AMD64_', '/DAMD64', '/D_WIN64', '/DNTDDI_VERSION=0x0A000000', '/D_WIN32_WINNT=0x0A00', '/DWINVER=0x0A00',
    '/DKMDF_VERSION_MAJOR=1', "/DKMDF_VERSION_MINOR=$($kmdf.Split('.')[1])", '/DPOOL_NX_OPTIN=1')
$clArgs += $inc | ForEach-Object { "/I$_" }
$clArgs += @("/Fo$out\mousevdesk.obj", "/Fd$out\mousevdesk.pdb", "$here\mousevdesk.c")
& $cl @clArgs
if ($LASTEXITCODE) { throw 'compile failed' }

$linkArgs = @('/nologo', '/DRIVER', '/SUBSYSTEM:NATIVE', '/ENTRY:FxDriverEntry', '/NODEFAULTLIB', '/RELEASE',
    '/NXCOMPAT', '/DYNAMICBASE', '/INTEGRITYCHECK', '/MERGE:_TEXT=.text', '/MERGE:_PAGE=PAGE', '/DEBUG',
    "/OUT:$out\mousevdesk.sys", "/PDB:$out\mousevdesk.pdb")
$linkArgs += $lib | ForEach-Object { "/LIBPATH:$_" }
$linkArgs += @("$out\mousevdesk.obj", 'ntoskrnl.lib', 'hal.lib', 'wmilib.lib', 'BufferOverflowFastFailK.lib',
    'WdfDriverEntry.lib', 'WdfLdr.lib')
& $link @linkArgs
if ($LASTEXITCODE) { throw 'link failed' }
Write-Host "built $out\mousevdesk.sys (WDK $ver, KMDF $kmdf)"
