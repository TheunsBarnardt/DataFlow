# Bumps [workspace.package] patch version in Cargo.toml and matching botflow-* entries in Cargo.lock.
# Intended for git pre-commit so the UI sidebar version (CARGO_PKG_VERSION) advances every commit.

$ErrorActionPreference = "Stop"

$root = git rev-parse --show-toplevel 2>$null
if (-not $root) {
    Write-Error "Not inside a git repository."
    exit 1
}

$cargoToml = Join-Path $root "Cargo.toml"
$cargoLock = Join-Path $root "Cargo.lock"

if (-not (Test-Path $cargoToml)) {
    Write-Error "Cargo.toml not found at $cargoToml"
    exit 1
}

$content = Get-Content -Raw -Path $cargoToml
$match = [regex]::Match(
    $content,
    '(?ms)\[workspace\.package\][^\[]*?^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"'
)

if (-not $match.Success) {
    Write-Error "Could not find [workspace.package] version in Cargo.toml"
    exit 1
}

$major = [int]$match.Groups[1].Value
$minor = [int]$match.Groups[2].Value
$patch = [int]$match.Groups[3].Value
$oldVersion = "$major.$minor.$patch"
$newVersion = "$major.$minor.$($patch + 1)"

$updatedToml = [regex]::Replace(
    $content,
    '(?ms)(\[workspace\.package\][^\[]*?^version\s*=\s*")\d+\.\d+\.\d+(")',
    "`${1}$newVersion`${2}",
    1
)

Set-Content -Path $cargoToml -Value $updatedToml -NoNewline

if (Test-Path $cargoLock) {
    $lock = Get-Content -Raw -Path $cargoLock
    $lock = [regex]::Replace(
        $lock,
        '(?m)(name = "botflow-[^"]+"\r?\nversion = ")' + [regex]::Escape($oldVersion) + '(")',
        "`${1}$newVersion`${2}"
    )
    Set-Content -Path $cargoLock -Value $lock -NoNewline
}

Write-Host "UI version $oldVersion -> $newVersion"
exit 0
