# Requires CPython 3.12 x64. Network access is opt-in, never part of launching the app.
[CmdletBinding(DefaultParameterSetName='Offline')]
param(
    [Parameter(Mandatory=$true)][string]$Python,
    [Parameter(Mandatory=$true,ParameterSetName='Offline')][string]$Wheelhouse,
    [Parameter(Mandatory=$true,ParameterSetName='Online')][switch]$Online
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$dist=if (Test-Path -LiteralPath (Join-Path $root 'dist') -PathType Container) { Join-Path $root dist } else { $root }
$launcher = Get-ChildItem -LiteralPath $dist -File -Filter 'Cu-grain-training-*.cmd' |
    Where-Object { $_.BaseName -match '^Cu-grain-training-(\d+\.\d+\.\d+)$' -and
        (Test-Path -LiteralPath (Join-Path $dist "cu-pad-grain-$($Matches[1]).exe") -PathType Leaf) -and
        (Test-Path -LiteralPath (Join-Path $dist "cu-grain-preprocess-$($Matches[1]).exe") -PathType Leaf) } |
    Sort-Object { [version]($_.BaseName.Substring('Cu-grain-training-'.Length)) } -Descending |
    Select-Object -First 1
if (!$launcher) { throw 'No matching Cu Grain launcher, app and preprocessor.' }
$check=$launcher.FullName
$target=Join-Path $dist 'python-env'
if (Test-Path -LiteralPath $target) { throw 'python-env already exists. Keep the existing environment and run the launcher with check.' }
$Python=(Resolve-Path -LiteralPath $Python).Path
& $Python -I -B -c "import sys,struct; sys.exit(0 if sys.version_info[:2]==(3,12) and struct.calcsize('P')==8 else 1)"
if ($LASTEXITCODE) { throw 'CPython 3.12 x64 is required.' }
if (!$Online) { $Wheelhouse=(Resolve-Path -LiteralPath $Wheelhouse).Path }
$requirements=Join-Path $PSScriptRoot 'requirements-cu128.txt'
$packages=Get-Content -LiteralPath $requirements -Encoding utf8
& $Python -I -B -m venv $target
if ($LASTEXITCODE) { throw 'Failed to create the project environment.' }
$exe=Join-Path $target 'Scripts\python.exe'
$argsBase=@('-I','-m','pip','--isolated','--disable-pip-version-check','install','--only-binary=:all:','--no-deps')
if ($Online) {
    $core=@($packages | Where-Object {$_ -notmatch '^torch(vision)?=='})
    $cuda=@($packages | Where-Object {$_ -match '^torch(vision)?=='})
    & $exe @argsBase --index-url https://pypi.org/simple @core
    if ($LASTEXITCODE) { throw 'PyPI dependency installation failed.' }
    & $exe @argsBase --index-url https://download.pytorch.org/whl/cu128 @cuda
} else {
    & $exe @argsBase --no-index --find-links $Wheelhouse -r $requirements
}
if ($LASTEXITCODE) { throw 'Check the pinned Python 3.12 Windows wheels.' }
& $exe -I -m pip --isolated --disable-pip-version-check check
if ($LASTEXITCODE) { throw 'Dependency check failed.' }
$previous=$env:CU_GRAIN_PYTHON
try {
    $env:CU_GRAIN_PYTHON=$exe
    & $check check
    if ($LASTEXITCODE) { throw 'Review diagnostics above.' }
} finally {
    $env:CU_GRAIN_PYTHON=$previous
}
