# Installs (or updates) Still for the current user by downloading the latest
# release's installer and running it silently.
#
#   irm https://raw.githubusercontent.com/vyeos/still/main/scripts/install.ps1 | iex
#
# To uninstall (same as Settings > Apps > Still > Uninstall):
#
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/vyeos/still/main/scripts/install.ps1))) -Uninstall
#
# The installer puts Still in %LOCALAPPDATA%\Programs\Still and adds a Start
# menu entry, Still under "Open with" for images, `still` on PATH and
# an entry in Settings > Apps. Nothing here needs administrator rights.

param(
    [switch]$Uninstall,
    # Run this installer instead of downloading the latest one.
    [string]$Installer
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue" # Invoke-WebRequest is far slower with the progress bar

$repo = "vyeos/still"
$uninstallKey = "Software\Microsoft\Windows\CurrentVersion\Uninstall\{CAB23E80-E27F-4BBA-A717-12FDA49E9636}_is1"

function Get-UninstallEntry {
    foreach ($root in "HKCU:", "HKLM:") {
        $entry = Get-ItemProperty "$root\$uninstallKey" -ErrorAction SilentlyContinue
        if ($entry) { return $entry }
    }
}

if ($Uninstall) {
    Get-Process still -ErrorAction SilentlyContinue | Stop-Process -Force
    $entry = Get-UninstallEntry
    if (-not $entry) {
        Write-Host "Still is not installed."
        return
    }
    $uninstaller = $entry.UninstallString.Trim('"')
    Start-Process $uninstaller -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait
    # The uninstaller hands over to a copy of itself and returns early; wait
    # for that copy to finish.
    for ($i = 0; $i -lt 60 -and (Get-UninstallEntry); $i++) { Start-Sleep 1 }
    if (Get-UninstallEntry) { throw "Still's uninstaller did not finish. Try Settings > Apps > Still > Uninstall." }
    Write-Host "Still is uninstalled."
    return
}

if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") {
    throw "Still's Windows installer is for x64 PCs only. On this PC, build it from source (see the README)."
}

$temp = Join-Path ([IO.Path]::GetTempPath()) "still-install-$([guid]::NewGuid())"
New-Item -ItemType Directory $temp | Out-Null
try {
    if (-not $Installer) {
        $Installer = "$temp\still-windows-x64-setup.exe"
        Write-Host "Downloading Still..."
        Invoke-WebRequest "https://github.com/$repo/releases/latest/download/still-windows-x64-setup.exe" -OutFile $Installer -UseBasicParsing
    }

    Write-Host "Installing Still..."
    $setup = Start-Process $Installer -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/CLOSEAPPLICATIONS" -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "The Still installer failed (exit code $($setup.ExitCode))." }

    Write-Host ""
    Write-Host "Still is installed. Open it from the Start menu, or run 'still' in a new terminal."
    Write-Host "To make it the default viewer: Settings > Apps > Default apps > Still, or right-click an image > Open with > Choose another app > Still > Always."
}
finally {
    Remove-Item $temp -Recurse -Force -ErrorAction SilentlyContinue
}
