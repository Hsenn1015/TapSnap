param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][ValidateSet("x64","arm64")][string]$Architecture,
    [Parameter(Mandatory)][string]$Output
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$outputDir = [IO.Directory]::CreateDirectory($Output).FullName
$payload = [IO.Directory]::CreateTempSubdirectory('tapsnap-native-package-')
try {
    Copy-Item -LiteralPath $exe -Destination (Join-Path $payload.FullName 'TapSnap.exe')
    $recognition = [IO.Directory]::CreateDirectory((Join-Path $payload.FullName 'Recognition')).FullName
    Copy-Item -LiteralPath "$PSScriptRoot/../TapSnap.Windows/Recognition/Install-Formula.ps1","$PSScriptRoot/../../Resources/formula-models.json" -Destination $recognition
    $label = "TapSnap-Rust-windows-$Architecture"
    $zip = Join-Path $outputDir "$label.zip"
    $setup = Join-Path $outputDir "$label-Setup.exe"
    Compress-Archive -Path "$($payload.FullName)/*" -DestinationPath $zip -Force

    $compiler = Get-Command makensis.exe -ErrorAction SilentlyContinue
    $nsis = if ($compiler) { $compiler.Source } else { Join-Path ${env:ProgramFiles(x86)} 'NSIS/makensis.exe' }
    if (!(Test-Path -LiteralPath $nsis) -and $env:GITHUB_ACTIONS -eq 'true') {
        choco install nsis --yes --no-progress
    }
    if (!(Test-Path -LiteralPath $nsis)) { throw 'Install NSIS to build the Windows installer.' }
    & $nsis /V2 "/DPAYLOAD=$($payload.FullName)" "/DOUTPUT=$setup" "/DARCH=$Architecture" '/DPRODUCT_NAME=TapSnap Rust Preview' '/DVERSION=0.3.2-rust.1' '/DFILE_VERSION=0.3.2.0' "$PSScriptRoot/../installer/TapSnap.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS failed with exit $LASTEXITCODE" }
    $sizes = Get-Item -LiteralPath $exe,$zip,$setup | Select-Object Name,Length
    $sizes | Format-Table
    if ($env:GITHUB_STEP_SUMMARY) { $sizes | ForEach-Object { "- $($_.Name)  $($_.Length) bytes" >> $env:GITHUB_STEP_SUMMARY } }
} finally {
    $payload.Delete($true)
}
