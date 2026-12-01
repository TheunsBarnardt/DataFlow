#Requires -Version 5.1
param(
    [string]$Server = "JNBUT-SQL04\I01",
    [switch]$SkipIndexes,
    [switch]$SkipPermissions
)

$ErrorActionPreference = "Stop"
$dir = $PSScriptRoot

function Invoke-SqlFile([string]$path) {
    Write-Host "=== $path ===" -ForegroundColor Cyan
    & sqlcmd -S $Server -E -C -b -i $path
    if ($LASTEXITCODE -ne 0) { throw "sqlcmd failed on $path (exit $LASTEXITCODE)" }
}

Invoke-SqlFile (Join-Path $dir "000_create_database.sql")
Invoke-SqlFile (Join-Path $dir "001_schema.sql")
if (-not $SkipPermissions) {
    Write-Host "Edit 002_permissions.sql password before first prod apply." -ForegroundColor Yellow
    Invoke-SqlFile (Join-Path $dir "002_permissions.sql")
}
Invoke-SqlFile (Join-Path $dir "003_views_rls.sql")
Invoke-SqlFile (Join-Path $dir "004_procedures.sql")
if (-not $SkipIndexes) {
    Invoke-SqlFile (Join-Path $dir "005_indexes.sql")
}

Write-Host "=== RefreshLatestValuation (Otto1890_DataApi) ===" -ForegroundColor Cyan
& sqlcmd -S $Server -E -d "Otto1890_DataApi" -C -b -Q "EXEC ai.RefreshLatestValuation; SELECT COUNT(*) AS LatestRows FROM ai.LatestValuation;"
if ($LASTEXITCODE -ne 0) { throw "RefreshLatestValuation failed" }

Write-Host "Done. Source DBs Otto1890_DataMart / DM_Wealth were not modified by this pack." -ForegroundColor Green
