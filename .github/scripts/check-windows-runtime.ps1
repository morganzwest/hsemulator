# Fails if a Windows program needs a C runtime DLL, which a clean Windows may not have.
# It also fails if the DLLs can't be listed, so a broken check never passes.
param([Parameter(Mandatory)][string]$Path)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "$Path does not exist" }

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path -LiteralPath $vswhere)) { throw "vswhere.exe was not found, so dumpbin.exe can't be located" }

$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -Last 1
if (-not $dumpbin) { throw 'dumpbin.exe was not found' }

# Includes DLLs that are loaded on first use
$output = & $dumpbin /nologo /dependents $Path
if ($LASTEXITCODE -ne 0) { throw "dumpbin.exe failed with exit code ${LASTEXITCODE}: $output" }

$dlls = @($output | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() })
# Every Windows program needs kernel32.dll, so a list without it wasn't read properly
if ($dlls -notcontains 'kernel32.dll') { throw "dumpbin.exe did not list the DLLs that $Path needs: $output" }

Write-Output "$Path needs:"
$dlls | ForEach-Object { Write-Output "  $_" }

# The Visual C++ runtime and its companions, and the Universal C Runtime (ucrtbase, api-ms-win-crt-*)
$runtime = @($dlls | Where-Object { $_ -match '^(vcruntime|msvcp|msvcr|ucrtbase|api-ms-win-crt-|concrt|vcomp|vcamp|vccorlib|mfc\d|atl\d)' })
if ($runtime) {
    throw "$Path needs C runtime DLLs: $($runtime -join ', '). Check that crt-static in .cargo/config.toml applies and that RUSTFLAGS is not set."
}
Write-Output 'No C runtime DLLs.'
