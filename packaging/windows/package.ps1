<#
.SYNOPSIS
  Build Cutkala for Windows and pack it.

.DESCRIPTION
  Produces, in dist\:
    Cutkala-Setup.exe      the installer (Inno Setup): Start menu, uninstaller, .cutkala files
    Cutkala-Portable.zip   a folder to unzip and run, which keeps its settings beside the app

  The app links the C runtime statically, so neither needs the Visual C++ redistributable.
  Neither is signed (no code-signing certificate), so Windows asks once before it runs a
  downloaded copy. The README says how to allow it.

  Needs: Rust with the MSVC toolchain, the Windows SDK (rc.exe) and Inno Setup 6.3 or later
  (ISCC.exe on the PATH, in its usual folder, or named by $env:ISCC).

.EXAMPLE
  pwsh packaging/windows/package.ps1
  pwsh packaging/windows/package.ps1 -SkipBuild     # pack what is already built
  pwsh packaging/windows/package.ps1 -BuildOnly     # build, pack nothing
#>
param(
  [switch] $SkipBuild,
  [switch] $BuildOnly,
  # Use only the crates already downloaded.
  [switch] $Offline
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Target = 'x86_64-pc-windows-msvc'

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# The version lives in one place: [workspace.package] version in the root Cargo.toml.
$Version = $null
$inPkg = $false
foreach ($line in Get-Content (Join-Path $Root 'Cargo.toml')) {
  if ($line -match '^\s*\[') { $inPkg = ($line.Trim() -eq '[workspace.package]'); continue }
  if ($inPkg -and $line -match '^\s*version\s*=\s*"([^"]+)"') { $Version = $Matches[1]; break }
}
if (-not $Version) { throw 'could not read [workspace.package] version from Cargo.toml' }
# Windows wants numbers only in a file's version.
$Version = ($Version -split '-')[0]

$Dist = Join-Path $Root 'dist'
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'target' }
$Exe = Join-Path $TargetDir "$Target\release\cutkala.exe"
Write-Output "Cutkala $Version for Windows ($Target)"

if (-not $SkipBuild) {
  if (-not $env:FILMCRAFT_BUILD_SHA) { $env:FILMCRAFT_BUILD_SHA = (git -C $Root rev-parse HEAD 2>$null) }
  if (-not $env:FILMCRAFT_BUILD_DATE) { $env:FILMCRAFT_BUILD_DATE = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd') }
  $env:FILMCRAFT_BUILD_CHANNEL = 'stable'
  # Static C runtime, for the app only: build scripts and macros keep the usual one.
  $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
  # No icon in the exe is an error here, not a warning.
  $env:FILMCRAFT_REQUIRE_WINRES = '1'
  $cargo = @('build', '--release', '--locked', '--target', $Target, '-p', 'filmcraft')
  if ($Offline) { $cargo += '--offline' }
  Push-Location $Root
  try { Invoke-Native 'cargo build' { cargo @cargo } } finally { Pop-Location }
}
if (-not (Test-Path $Exe)) { throw "$Exe is not built" }
if ($BuildOnly) { Write-Output "ok built $Exe"; return }

# ---- what is about to be packed ----------------------------------------------------------------
$bytes = [System.IO.File]::ReadAllBytes($Exe)
$pe = [BitConverter]::ToInt32($bytes, 0x3C)
$machine = [BitConverter]::ToUInt16($bytes, $pe + 4)
$subsystem = [BitConverter]::ToUInt16($bytes, $pe + 0x5C)
if ($machine -ne 0x8664) { throw "cutkala.exe is for machine 0x$('{0:X}' -f $machine), not 64-bit Intel and AMD" }
# 2 is a windowed app: 3 would open a black console window beside it.
if ($subsystem -ne 2) { throw "cutkala.exe has PE subsystem $subsystem, expected 2 (windowed)" }
$info = (Get-Item -LiteralPath $Exe).VersionInfo
if ($info.ProductName -ne 'Cutkala') { throw "cutkala.exe names its product '$($info.ProductName)', not Cutkala: the icon and version were not embedded" }
# A PC without Visual Studio has no vcruntime140.dll: the app must not ask for it.
$text = [System.Text.Encoding]::ASCII.GetString($bytes)
foreach ($dll in 'VCRUNTIME140', 'MSVCP140', 'api-ms-win-crt') {
  if ($text.IndexOf($dll, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "cutkala.exe needs $dll*.dll: it was not built with the static C runtime" }
}
$bytes = $null; $text = $null
Write-Output "ok cutkala.exe: 64-bit, windowed, static runtime, $([int]((Get-Item $Exe).Length / 1MB)) MB"

# ---- the files that are installed --------------------------------------------------------------
$Stage = Join-Path $TargetDir 'windows-package\Cutkala'
Remove-Item -Recurse -Force (Split-Path $Stage) -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Stage, $Dist | Out-Null
Copy-Item -LiteralPath $Exe -Destination $Stage
foreach ($f in 'NOTICE', 'LICENSE-MIT', 'LICENSE-APACHE', 'ATTRIBUTION.md') { Copy-Item -LiteralPath (Join-Path $Root $f) -Destination $Stage }

# It starts and says its version. A windowed app does not wait at the prompt, so wait for it here.
$out = Join-Path $TargetDir 'windows-package\version.txt'
$run = Start-Process -FilePath (Join-Path $Stage 'cutkala.exe') -ArgumentList '--version' -PassThru -NoNewWindow -RedirectStandardOutput $out
$null = $run.Handle # without it PowerShell forgets the exit code
# A message box waiting for a click once held GitHub's machine until the job ran out of time.
if (-not $run.WaitForExit(60000)) {
  $run.Kill()
  throw 'cutkala.exe --version did not end within a minute: is it waiting in a message box?'
}
if ($run.ExitCode -ne 0) { throw "cutkala.exe --version ended with exit code $($run.ExitCode)" }
Write-Output "ok cutkala.exe --version: $((Get-Content $out -Raw).Trim())"

# ---- installer ---------------------------------------------------------------------------------
$Iscc = @($env:ISCC, (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source, "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") |
  Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $Iscc) { throw 'Inno Setup is not installed: get it from https://jrsoftware.org/isdl.php, or name ISCC.exe in $env:ISCC' }
$Setup = Join-Path $Dist 'Cutkala-Setup.exe'
Remove-Item -Force $Setup -ErrorAction SilentlyContinue
Invoke-Native 'Inno Setup' { & $Iscc /Qp "/DVersion=$Version" "/DStage=$Stage" "/DRoot=$Root" "/DOut=$Dist" (Join-Path $PSScriptRoot 'cutkala.iss') }

# ---- portable zip ------------------------------------------------------------------------------
# With this file beside it the app keeps settings, logs and crash recovery in .\data.
Set-Content -Encoding ascii -Path (Join-Path $Stage 'portable.txt') -Value @(
  'Cutkala portable: settings, logs and crash recovery are kept in the data folder beside',
  'cutkala.exe. Delete this file to keep them in your Windows user folder instead.'
)
$Zip = Join-Path $Dist 'Cutkala-Portable.zip'
Remove-Item -Force $Zip -ErrorAction SilentlyContinue
Compress-Archive -Path $Stage -DestinationPath $Zip -CompressionLevel Optimal

Get-Item $Setup, $Zip | Format-Table Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
