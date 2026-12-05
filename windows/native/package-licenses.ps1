param([Parameter(Mandatory)]$Metadata,[Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$Metadata.packages | Select-Object name,version,license,repository | ConvertTo-Json | Set-Content -Encoding utf8 "$Destination/Rust-packages.json"
foreach ($package in $Metadata.packages) {
    $notices = Get-ChildItem -File -LiteralPath (Split-Path $package.manifest_path) |
        Where-Object { $_.Name -match '^(LICENSE|LICENCE|NOTICE|COPYING)([. _-]|$)' }
    if ($notices) {
        $dest = [IO.Directory]::CreateDirectory("$Destination/$($package.name)-$($package.version)").FullName
        $notices | Copy-Item -Destination $dest
    }
}
