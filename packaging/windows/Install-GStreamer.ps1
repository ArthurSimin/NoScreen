#Requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$Development,
    [string]$InstallDirectory = "$env:LOCALAPPDATA\Programs\gstreamer\1.0\msvc_x86_64"
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64') {
    throw 'This installer requires x64 Windows.'
}

$version = '1.28.9'
$fileName = "gstreamer-1.0-msvc-x86_64-$version.exe"
$download = "https://gstreamer.freedesktop.org/pkg/windows/$version/msvc/$fileName"
$sha256 = 'ce4008705e8c6fe92803535b82fb3d6551e183f438e6ef26682ac4d0aca61076'
$temporary = Join-Path ([IO.Path]::GetTempPath()) ('noscreen-gstreamer-' + [guid]::NewGuid().ToString('N'))
$installer = Join-Path $temporary $fileName
$installType = if ($Development) { 'devel' } else { 'runtime' }
$InstallDirectory = [IO.Path]::GetFullPath($InstallDirectory)

try {
    New-Item -ItemType Directory -Path $temporary | Out-Null
    Write-Host "Downloading GStreamer $version for Windows x64."
    Invoke-WebRequest -Uri $download -UseBasicParsing -OutFile $installer
    if ((Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash -ne $sha256) {
        throw 'GStreamer failed SHA-256 verification.'
    }

    $arguments = @('/CURRENTUSER', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
        "/TYPE=$installType", ('/DIR="{0}"' -f $InstallDirectory))
    $process = Start-Process -FilePath $installer -ArgumentList $arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "GStreamer setup exited with code $($process.ExitCode)."
    }
    if (-not (Test-Path -LiteralPath (Join-Path $InstallDirectory 'bin\gst-inspect-1.0.exe') -PathType Leaf)) {
        throw "GStreamer setup did not install the expected files in $InstallDirectory."
    }
    Write-Host "Installed GStreamer in $InstallDirectory."
} finally {
    if (Test-Path -LiteralPath $temporary) {
        Remove-Item -LiteralPath $temporary -Recurse -Force
    }
}
