param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Arch,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$NugetPackage,
    [string]$ModelsDirectory
)
$ErrorActionPreference = 'Stop'
$out = [IO.Directory]::CreateDirectory($OutputDirectory).FullName
$temp = [IO.Directory]::CreateTempSubdirectory('tapsnap-rapid-')
$target = @{x64='x86_64-pc-windows-msvc';arm64='aarch64-pc-windows-msvc'}[$Arch]
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$recognition = Join-Path $PSScriptRoot '../../TapSnap.Windows/Recognition'
try {
    cargo +stable build --locked --release --manifest-path $manifest --target $target
    if ($LASTEXITCODE) { throw "Rust OCR build failed ($LASTEXITCODE)." }
    $metadata = cargo +stable metadata --locked --format-version 1 --manifest-path $manifest --filter-platform $target | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Could not resolve OCR helper build metadata.' }
    $component = [IO.Directory]::CreateDirectory((Join-Path $temp.FullName 'payload/Components/RapidOCR')).FullName
    $exe = Join-Path $component 'tapsnap-rapid-ocr.exe'
    Copy-Item -LiteralPath "$($metadata.target_directory)/$target/release/tapsnap-rapid-ocr.exe" -Destination $exe
    $licenses = [IO.Directory]::CreateDirectory((Join-Path $component 'Licenses')).FullName
    $metadata.packages | Select-Object name,version,license,repository | ConvertTo-Json | Set-Content -Encoding utf8 "$licenses/Rust-packages.json"
    foreach ($package in $metadata.packages) {
        $notices = Get-ChildItem -File -LiteralPath (Split-Path $package.manifest_path) |
            Where-Object { $_.Name -match '^(LICENSE|LICENCE|NOTICE|COPYING)([. _-]|$)' }
        if ($notices) {
            $dest = [IO.Directory]::CreateDirectory("$licenses/$($package.name)-$($package.version)").FullName
            $notices | Copy-Item -Destination $dest
        }
    }
    if (!$NugetPackage) {
        $NugetPackage = Join-Path $temp.FullName 'onnxruntime.nupkg'
        Invoke-WebRequest 'https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.29.0/microsoft.ml.onnxruntime.1.29.0.nupkg' -OutFile $NugetPackage
    }
    $hash = '009e9845974a786b6923603b231f82ea1c5f1a84c74f15a8f5f659c7e8f93cd4863c120f2c0f31fd3a7a5879c1a3d587b6bfb3db732100b4e6464f18b62ebf60'
    if ((Get-FileHash -Algorithm SHA512 -LiteralPath $NugetPackage).Hash -ne $hash) { throw 'Unexpected ONNX Runtime package digest.' }
    $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $NugetPackage).Path)
    try {
        foreach ($dll in 'onnxruntime.dll','onnxruntime_providers_shared.dll') {
            $entry = $archive.GetEntry("runtimes/win-$Arch/native/$dll")
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,(Join-Path $component $dll))
        }
        foreach ($name in 'LICENSE','ThirdPartyNotices.txt') {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($archive.GetEntry($name),"$licenses/ONNXRuntime-$name")
        }
    } finally { $archive.Dispose() }

    $models = [IO.Directory]::CreateDirectory("$component/models/v5").FullName
    if ($ModelsDirectory) {
        $catalog = Get-Content -LiteralPath "$recognition/ocr-models.json" -Raw -Encoding utf8 | ConvertFrom-Json
        foreach ($entry in $catalog.files) {
            $file = Join-Path $ModelsDirectory $entry.name
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $entry.sha256) { throw "Invalid model: $file" }
            Copy-Item -LiteralPath $file -Destination $models
        }
    } else {
        & "$recognition/Install-RapidOcrModels.ps1" -Destination $models -IncludeBundled
    }
    Copy-Item -LiteralPath "$recognition/ocr-models.json" -Destination $models
    Copy-Item -LiteralPath "$recognition/RapidOcr-LICENSE.txt" -Destination $licenses

    # Run the packaged executable with the same input, DLL path and models used by the app.
    $process = [Diagnostics.ProcessStartInfo]::new($exe)
    $process.UseShellExecute = $false
    $process.ArgumentList.Add($models)
    $process.Environment['ORT_DYLIB_PATH'] = Join-Path $component 'onnxruntime.dll'
    $process.RedirectStandardInput = $true
    $process.RedirectStandardOutput = $true
    $process.StandardOutputEncoding = [Text.Encoding]::UTF8
    $child = [Diagnostics.Process]::Start($process)
    try {
        $inputImage = [IO.File]::ReadAllBytes("$PSScriptRoot/tests/chinese-english.png")
        $child.StandardInput.BaseStream.Write($inputImage,0,$inputImage.Length)
        $child.StandardInput.Close()
        $read = $child.StandardOutput.ReadToEndAsync()
        if (!$child.WaitForExit(120000)) { $child.Kill(); throw 'OCR verification timed out.' }
        if ($child.ExitCode) { throw "OCR process failed ($($child.ExitCode))." }
        $lines = ConvertFrom-Json -InputObject $read.GetAwaiter().GetResult() -NoEnumerate
        $text = ($lines | ForEach-Object { $_[0] }) -join ''
        if ($text.Replace(' ','') -notmatch '截图工具' -or $text.Replace(' ','') -notmatch 'TapSnap2026') {
            throw "Unexpected recognition: $text"
        }
        foreach ($line in $lines) {
            if ($line.Count -ne 5 -or $line[1] -lt 0 -or $line[2] -lt 0 -or $line[3] -le $line[1] -or
                $line[4] -le $line[2] -or $line[3] -gt 560 -or $line[4] -gt 150) { throw 'Invalid OCR text bounds.' }
        }
        Write-Output "Verified $Arch PP-OCRv5: $text"
    } finally { $child.Dispose() }
    $zip = Join-Path $out "TapSnap-Rust-OCR-windows-$Arch.zip"
    Compress-Archive -Path "$($temp.FullName)/payload/Components" -DestinationPath $zip -Force
    Get-Item -LiteralPath $zip | Select-Object Name,Length
} finally { $temp.Delete($true) }
