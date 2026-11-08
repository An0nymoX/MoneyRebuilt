# Renders one MoneyRebuilt screen to a PNG using the app's built-in
# screenshot hook (no desktop automation).
#   tools\devshot.ps1 -File sample.mny -Nav register:2 -Out out.png [-Size 1360x860] [-Period 2026-10] [-Theme light]
param(
    [Parameter(Mandatory)] [string]$File,
    [Parameter(Mandatory)] [string]$Out,
    [string]$Nav = "home",
    [string]$Size = "1360x860",
    [string]$Period = "",
    [string]$Theme = "",
    [string]$Exe = "$PSScriptRoot\..\target\debug\moneyrebuilt.exe"
)
$env:MR_SHOT = $Out
$env:MR_NAV = $Nav
$env:MR_SIZE = $Size
if ($Period) { $env:MR_PERIOD = $Period } else { Remove-Item Env:MR_PERIOD -ErrorAction SilentlyContinue }
if ($Theme) { $env:MR_THEME = $Theme } else { Remove-Item Env:MR_THEME -ErrorAction SilentlyContinue }
$p = Start-Process -FilePath $Exe -ArgumentList "`"$File`"" -PassThru
if (-not $p.WaitForExit(30000)) { $p.Kill(); Write-Error "timed out"; exit 1 }
foreach ($v in "MR_SHOT", "MR_NAV", "MR_SIZE", "MR_PERIOD", "MR_THEME") { Remove-Item "Env:$v" -ErrorAction SilentlyContinue }
if (Test-Path $Out) { "saved $Out" } else { Write-Error "no screenshot produced"; exit 1 }
