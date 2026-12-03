param([switch]$Release)

$ErrorActionPreference = 'Stop'
$previousToolchain = $env:RUSTUP_TOOLCHAIN
$previousPublic = $env:ZORUI_PUBLIC
$previousZip = $env:ZORSETUP_ZIP
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
$env:ZORUI_PUBLIC = '1'
$env:ZORSETUP_ZIP = $null

try {
    Write-Host 'Running Node tests'
    node --experimental-test-module-mocks --test 'tests/*.test.mjs'
    if ($LASTEXITCODE -ne 0) { throw 'Node tests failed' }

    $tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
    $testProfile = Join-Path $tempRoot ('zor-ui-ci-profile-' + [Guid]::NewGuid().ToString('N'))
    $testEnvironment = @{
        USERPROFILE = Join-Path $testProfile 'home'
        APPDATA = Join-Path $testProfile 'roaming'
        LOCALAPPDATA = Join-Path $testProfile 'local'
        ProgramData = Join-Path $testProfile 'program-data'
        # Settings and other tests share process-wide state.
        RUST_TEST_THREADS = '1'
    }
    if (-not $env:CARGO_HOME) { $testEnvironment.CARGO_HOME = Join-Path $env:USERPROFILE '.cargo' }
    if (-not $env:RUSTUP_HOME) { $testEnvironment.RUSTUP_HOME = Join-Path $env:USERPROFILE '.rustup' }
    $previousEnvironment = @{}
    New-Item -ItemType Directory -Path $testProfile | Out-Null
    try {
        New-Item -ItemType Directory -Path $testEnvironment.USERPROFILE, $testEnvironment.APPDATA,
            $testEnvironment.LOCALAPPDATA, $testEnvironment.ProgramData | Out-Null
        foreach ($name in $testEnvironment.Keys) {
            $previousEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
            Set-Item -Path "Env:$name" -Value $testEnvironment[$name]
        }

        Write-Host 'Running public app and service tests'
        cargo test --locked --features discord --manifest-path native/zor-ui/Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw 'App or service tests failed' }

        Write-Host 'Running installer tests'
        cargo test --locked --manifest-path native/zor-setup/Cargo.toml
        if ($LASTEXITCODE -ne 0) { throw 'Installer tests failed' }
    } finally {
        foreach ($name in $previousEnvironment.Keys) {
            Set-Item -Path "Env:$name" -Value $previousEnvironment[$name]
        }
        $profileDirectory = Get-Item -LiteralPath $testProfile
        if ($profileDirectory.Parent.FullName -ne (Split-Path -Parent $testProfile) -or ($profileDirectory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected test profile directory: $testProfile"
        }
        Remove-Item -LiteralPath $testProfile -Recurse -Force
    }

    if ($Release) {
        Write-Host 'Building and verifying the release candidate'
        .\scripts\build-release.ps1
        python (Join-Path $PSScriptRoot 'verify-release.py')
        if ($LASTEXITCODE -ne 0) { throw 'Release verification failed' }
    }
} finally {
    $env:RUSTUP_TOOLCHAIN = $previousToolchain
    $env:ZORUI_PUBLIC = $previousPublic
    $env:ZORSETUP_ZIP = $previousZip
}
