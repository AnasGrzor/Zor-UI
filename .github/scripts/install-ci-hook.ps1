$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path

$customHooks = git -C $repo config --get core.hooksPath
if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 1) { throw 'Could not read Git hook configuration' }
if ($customHooks) { throw "This clone uses core.hooksPath=$customHooks. Add the Zor UI pre-push hook to that hook setup." }

$hooks = git -C $repo rev-parse --path-format=absolute --git-path hooks
if ($LASTEXITCODE -ne 0) { throw 'Could not find the Git hooks directory' }
$hook = Join-Path $hooks 'pre-push'
if ((Test-Path -LiteralPath $hook) -and -not (Select-String -LiteralPath $hook -SimpleMatch '# Zor UI local CI hook' -Quiet)) {
    throw "A pre-push hook already exists at $hook. Add the Zor UI check to that hook."
}

$support = Join-Path $hooks 'zor-ui-ci'
New-Item -ItemType Directory -Force $support | Out-Null
foreach ($file in 'check-ci.ps1', 'verify-release.py') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $support -Force
}
Copy-Item -LiteralPath (Join-Path $repo '.githooks/pre-push') -Destination $hook -Force
Write-Host "Installed the Zor UI pre-push hook at $hook"
