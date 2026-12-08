param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][ValidateSet("x64","arm64")][string]$Architecture,
    [Parameter(Mandatory)][string]$Output,
    [string]$Label = 'Rust',
    [string]$ProductName = 'TapSnap',
    [string]$Version = '0.4.0',
    [string]$FileVersion = '0.4.0.0',
    [string]$OcrPackage = '',
    [switch]$SkipOcr
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
# A basic installation must start on a standard Windows machine without a separate VC++ or .NET runtime.
$stream = [IO.File]::OpenRead($exe)
$pe = [Reflection.PortableExecutable.PEReader]::new($stream)
try {
    $imports = $pe.GetSectionData($pe.PEHeaders.PEHeader.ImportTableDirectory.RelativeVirtualAddress).GetReader()
    while ($imports.RemainingBytes -ge 20) {
        $imports.Offset += 12
        $nameRva = $imports.ReadInt32()
        $imports.Offset += 4
        if (!$nameRva) { break }
        $reader = $pe.GetSectionData($nameRva).GetReader()
        $dll = ''
        while (($byte = $reader.ReadByte()) -ne 0) { $dll += [char]$byte }
        if ($dll -match '^(VCRUNTIME|MSVCP1|mscoree|hostfxr)') { throw "Basic package imports a separate runtime: $dll" }
    }
} finally { $pe.Dispose(); $stream.Dispose() }
$outputDir = [IO.Directory]::CreateDirectory($Output).FullName
$payload = [IO.Directory]::CreateTempSubdirectory('tapsnap-native-package-')
try {
    Copy-Item -LiteralPath $exe -Destination (Join-Path $payload.FullName 'TapSnap.exe')
    $recognition = [IO.Directory]::CreateDirectory((Join-Path $payload.FullName 'Recognition')).FullName
    Copy-Item -LiteralPath "$PSScriptRoot/../shared/Recognition/Install-Formula.ps1","$PSScriptRoot/../../Resources/formula-models.json" -Destination $recognition
    $target = @{'x64'='x86_64-pc-windows-msvc';'arm64'='aarch64-pc-windows-msvc'}[$Architecture]
    $metadata = cargo +stable metadata --locked --format-version 1 --manifest-path "$PSScriptRoot/Cargo.toml" --filter-platform $target | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Could not read dependency licenses.' }
    $licenses = [IO.Directory]::CreateDirectory((Join-Path $payload.FullName 'Licenses')).FullName
    & "$PSScriptRoot/package-licenses.ps1" -Metadata $metadata -Destination $licenses
    if (-not $SkipOcr) {
        $ocrArchive = $OcrPackage
        $tempOcrDir = $null
        try {
            if ([string]::IsNullOrWhiteSpace($ocrArchive)) {
                $tempOcrDir = [IO.Directory]::CreateTempSubdirectory('tapsnap-ocr-build-')
                & "$PSScriptRoot/rapid-ocr/package.ps1" -Arch $Architecture -OutputDirectory $tempOcrDir.FullName
                $ocrArchive = Join-Path $tempOcrDir.FullName "TapSnap-Rust-OCR-windows-$Architecture.zip"
            }
            $resolvedOcr = (Resolve-Path -LiteralPath $ocrArchive).Path
            if (Test-Path -LiteralPath $resolvedOcr -PathType Container) {
                $componentsSrc = if (Test-Path -LiteralPath (Join-Path $resolvedOcr 'Components')) {
                    Join-Path $resolvedOcr 'Components'
                } else {
                    $resolvedOcr
                }
                Copy-Item -LiteralPath $componentsSrc -Destination $payload.FullName -Recurse -Force
            } else {
                Expand-Archive -LiteralPath $resolvedOcr -DestinationPath $payload.FullName -Force
            }
            foreach ($required in @(
                'Components/RapidOCR/tapsnap-rapid-ocr.exe',
                'Components/RapidOCR/onnxruntime.dll',
                'Components/RapidOCR/models/v5/ch_PP-OCRv5_mobile_det.onnx',
                'Components/RapidOCR/models/v5/ch_PP-OCRv5_rec_mobile.onnx'
            )) {
                if (!(Test-Path -LiteralPath (Join-Path $payload.FullName $required))) {
                    throw "Bundled OCR component is missing required file: $required"
                }
            }
        } finally {
            if ($tempOcrDir) { $tempOcrDir.Delete($true) }
        }
    }
    $namePrefix = if ([string]::IsNullOrWhiteSpace($Label)) { "TapSnap-windows-$Architecture" } else { "TapSnap-$Label-windows-$Architecture" }
    $zip = Join-Path $outputDir "$namePrefix.zip"
    $setup = Join-Path $outputDir "$namePrefix-Setup.exe"
    Compress-Archive -Path "$($payload.FullName)/*" -DestinationPath $zip -Force

    $compiler = Get-Command makensis.exe -ErrorAction SilentlyContinue
    $nsis = if ($compiler) { $compiler.Source } else { Join-Path ${env:ProgramFiles(x86)} 'NSIS/makensis.exe' }
    if (!(Test-Path -LiteralPath $nsis) -and $env:GITHUB_ACTIONS -eq 'true') {
        choco install nsis --yes --no-progress
    }
    if (!(Test-Path -LiteralPath $nsis)) { throw 'Install NSIS to build the Windows installer.' }
    & $nsis /V2 "/DPAYLOAD=$($payload.FullName)" "/DOUTPUT=$setup" "/DARCH=$Architecture" "/DPRODUCT_NAME=$ProductName" "/DVERSION=$Version" "/DFILE_VERSION=$FileVersion" "$PSScriptRoot/../installer/TapSnap.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS failed with exit $LASTEXITCODE" }
    if ((Get-Item -LiteralPath $setup).VersionInfo.ProductVersion -ne $Version) {
        throw "Setup.exe product version does not match $Version."
    }
    $sizes = Get-Item -LiteralPath $exe,$zip,$setup | Select-Object Name,Length
    $sizes | Format-Table
    if ($env:GITHUB_STEP_SUMMARY) { $sizes | ForEach-Object { "- $($_.Name)  $($_.Length) bytes" >> $env:GITHUB_STEP_SUMMARY } }
} finally {
    $payload.Delete($true)
}
