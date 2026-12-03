[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'TapSnap/ocr-models/v5'),
    [switch]$IncludeBundled
)
$ErrorActionPreference = 'Stop'

$manifestPath = Join-Path $PSScriptRoot 'ocr-models.json'
if (!(Test-Path -LiteralPath $manifestPath)) {
    throw "Cannot find model manifest at $manifestPath."
}

$manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
New-Item -ItemType Directory -Force -Path $Destination | Out-Null

foreach ($entry in $manifest.files) {
    if (-not $IncludeBundled -and -not $entry.required) { continue }
    $target = Join-Path $Destination $entry.name
    $expected = $entry.sha256.ToLowerInvariant()
    if ((Test-Path -LiteralPath $target) -and
        ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant() -eq $expected)) {
        Write-Output "Verified $($entry.name)"
        continue
    }

    $downloaded = $false
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        $temp = Join-Path $Destination "$($entry.name).$([guid]::NewGuid().ToString('N')).download"
        try {
            Write-Output "Downloading $($entry.name) (attempt $attempt/3)..."
            Invoke-WebRequest -Uri $entry.url -OutFile $temp -UseBasicParsing
            $actual = (Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $expected) {
                throw "SHA-256 mismatch for $($entry.name): expected $expected, got $actual."
            }
            Move-Item -LiteralPath $temp -Destination $target -Force
            $downloaded = $true
            break
        } catch {
            if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Force }
            if ($attempt -eq 3) { throw }
            Start-Sleep -Seconds (2 * $attempt)
        }
    }
    if (-not $downloaded) {
        throw "Failed to download $($entry.name)."
    }
}

Write-Output "TapSnap PP-OCRv5 models are ready at $Destination."
