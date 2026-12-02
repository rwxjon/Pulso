#Requires -Version 5.1
<#
.SYNOPSIS
    Install Pulso from this repository on Windows.

.DESCRIPTION
    Checks each requirement (Rust, Visual Studio C++ Build Tools), asks before
    installing anything, builds Pulso with cargo, downloads Spotify Soloist from
    Spotify and runs `pulso doctor`.

    Run it from the cloned repository:
        powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1

.PARAMETER Yes
    Answer yes to every prompt (non-interactive).
.PARAMETER DryRun
    Show what would be done without changing anything.
.PARAMETER NoSoloist
    Do not download Spotify Soloist.
.PARAMETER UpdateSoloist
    Only download the current Soloist build (builds expire after 90 days).
.PARAMETER Uninstall
    Remove Pulso and the Soloist copy installed by this script.
#>
[CmdletBinding()]
param(
    [switch]$Yes,
    [switch]$DryRun,
    [switch]$NoSoloist,
    [switch]$UpdateSoloist,
    [switch]$Uninstall
)

# Compatible con Windows PowerShell 5.1 (el que trae Windows) y PowerShell 7.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$SoloistUrl = 'https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip'
$SoloistPage = 'https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates'
$SoloistKeys = 'https://developer.spotify.com/dashboard/soloist'
$RedirectUri = 'http://127.0.0.1:8898/callback'
$BuildToolsPage = 'https://visualstudio.microsoft.com/visual-cpp-build-tools/'

# --- Utilidades ---------------------------------------------------------------

function Write-Step([string]$Message) { Write-Host "==> $Message" -ForegroundColor Cyan }
function Write-Ok([string]$Message) { Write-Host " ok $Message" -ForegroundColor Green }
function Write-Warn([string]$Message) { Write-Warning $Message }

# Ejecuta un bloque, o solo lo describe en modo -DryRun.
function Invoke-Step([string]$Description, [scriptblock]$Action) {
    if ($DryRun) {
        Write-Host "   [dry-run] $Description"
    } else {
        & $Action
    }
}

# PowerShell 5.1 no detiene el script si un programa externo falla: se comprueba el código.
function Invoke-Native([string]$FilePath, [string[]]$Arguments) {
    & $FilePath @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "'$FilePath $($Arguments -join ' ')' failed with exit code $LASTEXITCODE."
    }
}

function Confirm-Step([string]$Question) {
    if ($Yes -or $DryRun) { return $true }
    $answer = Read-Host "$Question [y/N]"
    return $answer -match '^(y|yes)$'
}

function Test-Command([string]$Name) {
    return [bool](Get-Command $Name -ErrorAction SilentlyContinue)
}

# --- Detección ----------------------------------------------------------------

function Assert-Platform {
    if ($env:OS -ne 'Windows_NT') {
        throw 'This script is for Windows. On macOS or Linux, run ./scripts/install.sh'
    }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
        throw "Unsupported architecture: $env:PROCESSOR_ARCHITECTURE. Pulso and Soloist support Windows x64."
    }
    Write-Ok "System: Windows x64"
}

function Get-RepoRoot {
    $root = Split-Path -Parent $PSScriptRoot
    $manifest = Join-Path $root 'Cargo.toml'
    if (-not (Test-Path $manifest) -or -not (Select-String -Path $manifest -Pattern '^name = "pulso"' -Quiet)) {
        throw 'Run this script from a clone of the Pulso repository.'
    }
    return $root
}

function Get-CargoHome {
    if ($env:CARGO_HOME) { return $env:CARGO_HOME }
    return (Join-Path $env:USERPROFILE '.cargo')
}

# cargo install deja el binario en $CARGO_INSTALL_ROOT\bin o $CARGO_HOME\bin.
function Get-CargoBin {
    if ($env:CARGO_INSTALL_ROOT) { return (Join-Path $env:CARGO_INSTALL_ROOT 'bin') }
    return (Join-Path (Get-CargoHome) 'bin')
}

function Add-CargoToPath {
    $bin = Join-Path (Get-CargoHome) 'bin'
    if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$bin;$env:Path" }
}

# --- Requisitos ---------------------------------------------------------------

function Install-Rust([string]$TempDir) {
    if ((Test-Command 'rustup') -and (Test-Command 'cargo')) {
        Write-Ok "Rust: $((& rustup --version 2>$null) | Select-Object -First 1)"
        return
    }
    Write-Step 'Rust is not installed. It is needed to build Pulso.'
    Write-Host '   The official installer (https://rustup.rs) installs it in your user profile and adds it to your PATH.'
    if (-not (Confirm-Step 'Install Rust now?')) { throw 'Rust is required. Install it from https://rustup.rs and rerun.' }
    Invoke-Step 'download https://win.rustup.rs/x86_64 and run rustup-init.exe -y --profile minimal --default-toolchain none' {
        $installer = Join-Path $TempDir 'rustup-init.exe'
        Invoke-WebRequest -UseBasicParsing -Uri 'https://win.rustup.rs/x86_64' -OutFile $installer
        # La versión exacta la instala rustup al compilar, desde rust-toolchain.toml.
        Invoke-Native $installer @('-y', '--profile', 'minimal', '--default-toolchain', 'none')
        Add-CargoToPath
        Write-Ok 'Rust installed'
    }
}

function Test-VsBuildTool {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { return $false }
    $path = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return [bool]$path
}

function Install-VsBuildTool {
    if (Test-VsBuildTool) {
        Write-Ok 'Visual Studio C++ Build Tools'
        return
    }
    Write-Step 'Rust needs the Visual Studio C++ Build Tools (compiler, linker and Windows SDK).'
    if (-not (Test-Command 'winget')) {
        throw "winget is not available. Install the C++ Build Tools from $BuildToolsPage (workload 'Desktop development with C++') and rerun."
    }
    Write-Host '   They are installed with winget from Microsoft. Windows asks for administrator approval,'
    Write-Host '   and installing them accepts the Visual Studio Build Tools license.'
    if (-not (Confirm-Step 'Install the Visual Studio C++ Build Tools now (several GB)?')) {
        throw "Install them from $BuildToolsPage and rerun."
    }
    Invoke-Step 'winget install Microsoft.VisualStudio.2022.BuildTools (C++ workload)' {
        Invoke-Native 'winget' @(
            'install', '--id', 'Microsoft.VisualStudio.2022.BuildTools', '--exact', '--source', 'winget',
            '--accept-package-agreements', '--accept-source-agreements',
            '--override', '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
        )
        if (-not (Test-VsBuildTool)) {
            throw 'The Build Tools installer finished, but the C++ tools were not found. Restart Windows and rerun.'
        }
        Write-Ok 'Visual Studio C++ Build Tools installed'
    }
}

# --- Pulso y Soloist ----------------------------------------------------------

function Install-Pulso([string]$RepoRoot) {
    Write-Step 'Building and installing Pulso (the first build takes a few minutes)'
    Invoke-Step "cargo install --path $RepoRoot --locked" {
        Invoke-Native 'cargo' @('install', '--path', $RepoRoot, '--locked')
        Write-Ok "Pulso installed in $(Get-CargoBin)"
    }
}

function Get-PulsoPath([string]$Key) {
    $pulso = Join-Path (Get-CargoBin) 'pulso.exe'
    if (-not (Test-Path $pulso)) { return $null }
    foreach ($line in (& $pulso paths 2>$null)) {
        if ($line -like "$Key=*") { return $line.Substring($Key.Length + 1) }
    }
    return $null
}

# Defensa antes de borrar nada: la carpeta debe ser la de Pulso.
function Assert-ManagedDir([string]$Dir) {
    if ($Dir -notmatch '\\Pulso\\bin$') { throw "Refusing to manage an unexpected Soloist folder: $Dir" }
}

function Install-Soloist([string]$TempDir) {
    if ($NoSoloist) { return }
    if ($DryRun) {
        Write-Host "   [dry-run] download $SoloistUrl into Pulso's soloist folder (see pulso paths)"
        return
    }
    $dir = Get-PulsoPath 'soloist_dir'
    if (-not $dir) { throw "Could not ask Pulso where to place Soloist. Is $(Get-CargoBin)\pulso.exe installed?" }
    Assert-ManagedDir $dir
    Write-Step "Downloading Spotify Soloist from Spotify ($SoloistUrl)"
    Write-Host '   Soloist is Spotify''s software, downloaded from Spotify and never bundled with Pulso.'
    if (-not (Confirm-Step "Download Soloist into $dir?")) {
        Write-Warn "Skipped Soloist. Download it yourself from $SoloistPage"
        return
    }
    $archive = Join-Path $TempDir 'soloist.zip'
    $extracted = Join-Path $TempDir 'soloist'
    Invoke-WebRequest -UseBasicParsing -Uri $SoloistUrl -OutFile $archive
    Expand-Archive -Path $archive -DestinationPath $extracted -Force
    $exe = Get-ChildItem -Path $extracted -Recurse -Filter 'soloist.exe' | Select-Object -First 1
    if (-not $exe) { throw "The Soloist archive did not contain soloist.exe. See $SoloistPage" }
    Get-ChildItem -Path $extracted -Recurse -File | Unblock-File
    # Spotify no publica checksums: como mínimo se comprueba que el binario arranca.
    & $exe.FullName --version *> $null
    if ($LASTEXITCODE -ne 0) { throw 'The downloaded Soloist does not run on this system.' }
    # Se copia la carpeta completa para conservar los avisos de licencias que traiga.
    $staging = "$dir.new"
    if (Test-Path $staging) { Remove-Item -Recurse -Force $staging }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dir) | Out-Null
    Copy-Item -Recurse -Path $exe.DirectoryName -Destination $staging
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    Move-Item -Path $staging -Destination $dir
    $version = (& (Join-Path $dir 'soloist.exe') --version 2>$null) | Select-Object -First 1
    Write-Ok "Soloist: $version"
}

function Invoke-Doctor {
    if ($DryRun) { return }
    Write-Step 'Checking the installation (pulso doctor)'
    & (Join-Path (Get-CargoBin) 'pulso.exe') doctor
    if ($LASTEXITCODE -ne 0) { Write-Warn 'Some checks did not pass yet. The next steps below cover the usual ones.' }
}

function Show-NextStep {
    $title = 'Pulso is installed. To finish setting up Spotify:'
    if ($DryRun) { $title = 'After a real install, finish setting up Spotify:' }
    Write-Host @"

$title

  1. Create your Soloist API key (Spotify Premium): $SoloistKeys
  2. Create a Spotify app at https://developer.spotify.com/dashboard and add this
     redirect URI: $RedirectUri
  3. Open a new terminal (Windows Terminal is recommended) and run: pulso
     Pulso asks for the app's Client ID and, in Settings (6), for the Soloist key (Shift+K).

Soloist builds expire after 90 days. Update with:
  powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -UpdateSoloist
Full guide: docs\INSTALL.md
"@
}

function Invoke-Uninstall {
    $dir = Get-PulsoPath 'soloist_dir'
    $data = Get-PulsoPath 'data'
    $cache = Get-PulsoPath 'cache'
    if (-not (Confirm-Step 'Remove Pulso and the Soloist copy installed by this script?')) { return }
    if ($dir -and (Test-Path $dir)) {
        Assert-ManagedDir $dir
        Invoke-Step "remove $dir" { Remove-Item -Recurse -Force $dir }
    }
    Invoke-Step 'cargo uninstall pulso' { Invoke-Native 'cargo' @('uninstall', 'pulso') }
    Write-Host ''
    Write-Host 'Your Spotify sign-in and settings were kept:'
    Write-Host "  $data and $cache"
    Write-Host 'Delete those folders to remove them. Remove Rust with: rustup self uninstall'
}

# --- Principal ----------------------------------------------------------------

$tempDir = Join-Path ([IO.Path]::GetTempPath()) ("pulso-install-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempDir | Out-Null
$exitCode = 0
try {
    $repoRoot = Get-RepoRoot
    Add-CargoToPath
    if ($Uninstall) {
        Invoke-Uninstall
    } elseif ($UpdateSoloist) {
        Assert-Platform
        if (-not (Test-Path (Join-Path (Get-CargoBin) 'pulso.exe'))) { throw 'Install Pulso first: .\scripts\install.ps1' }
        Install-Soloist $tempDir
    } else {
        if ($DryRun) { Write-Step 'Dry run: nothing will be changed' }
        Assert-Platform
        Install-Rust $tempDir
        Install-VsBuildTool
        Install-Pulso $repoRoot
        Install-Soloist $tempDir
        Invoke-Doctor
        Show-NextStep
    }
} catch {
    Write-Host "error: $($_.Exception.Message)" -ForegroundColor Red
    $exitCode = 1
} finally {
    # Se borran siempre los temporales, también si algo falla.
    Remove-Item -Recurse -Force $tempDir -ErrorAction SilentlyContinue
}
exit $exitCode
