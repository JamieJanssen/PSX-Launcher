$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $messages = cargo build --release --message-format=json-render-diagnostics
    $buildExitCode = $LASTEXITCODE
    $events = $messages | ForEach-Object { ConvertFrom-Json -InputObject $_ }
    $events | Where-Object { $_.reason -eq 'compiler-message' -and $_.message.rendered } |
        ForEach-Object { Write-Host $_.message.rendered -NoNewline }
    if ($buildExitCode -ne 0) {
        throw "Cargo build failed (exit code $buildExitCode)."
    }
    $artifact = $events |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'psx-launcher-rust' -and $_.executable } |
        Select-Object -Last 1
    if (-not $artifact) {
        throw 'Cargo did not report the PSX Launcher executable.'
    }
    $destination = Join-Path (Split-Path -Parent $artifact.executable) 'PSX Launcher.exe'
    Copy-Item -LiteralPath $artifact.executable -Destination $destination -Force
    Write-Host "Built: $destination"
} finally {
    Pop-Location
}
