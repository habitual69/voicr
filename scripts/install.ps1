# Installs or updates voicr on Windows:
#
#   irm https://github.com/habitual69/voicr/releases/latest/download/install.ps1 | iex
#
# Optional settings, as environment variables:
#   VOICR_VERSION      a release tag such as v0.5.0 (default: the latest release)
#   VOICR_INSTALL_DIR  target folder (default: where voicr already is, otherwise
#                      %LOCALAPPDATA%\Programs\voicr)
#
# Keep this file ASCII and compatible with Windows PowerShell 5.1.

function Install-Voicr {
    # Local to this function, so the caller's session keeps its own settings.
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # the progress bar slows 5.1 down a lot
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'voicr needs 64-bit Windows.'
    }

    $releases = 'https://github.com/habitual69/voicr/releases'
    $asset = 'voicr-windows-x86_64.exe'
    $url = "$releases/latest/download"
    if ($env:VOICR_VERSION) {
        if ($env:VOICR_VERSION -notmatch '^v[0-9A-Za-z.-]+$') {
            throw "VOICR_VERSION must be a release tag such as v0.5.0, not '$env:VOICR_VERSION'."
        }
        $url = "$releases/download/$env:VOICR_VERSION"
    }

    # Update an existing copy in place: a second one could be hidden behind it.
    $existing = Get-Command voicr.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($env:VOICR_INSTALL_DIR) {
        $dir = $env:VOICR_INSTALL_DIR
    } elseif ($existing) {
        $dir = Split-Path -Parent $existing.Source
    } else {
        $dir = Join-Path $env:LOCALAPPDATA 'Programs\voicr'
    }
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $dir = (Resolve-Path -LiteralPath $dir).ProviderPath
    $target = Join-Path $dir 'voicr.exe'
    $new = Join-Path $dir 'voicr.new.exe'
    $old = Join-Path $dir 'voicr.old.exe'

    try {
        Write-Host "Downloading voicr to $dir ..."
        try {
            $sums = (Invoke-WebRequest -UseBasicParsing "$url/SHA256SUMS").Content
        } catch {
            throw "Could not get the checksums from $url. Check your connection and that the release exists. ($_)"
        }
        # GitHub serves the file as binary, which arrives as bytes.
        if ($sums -is [byte[]]) { $sums = [Text.Encoding]::ASCII.GetString($sums) }
        $line = $sums -split "`n" | Where-Object { $_ -match "^[0-9a-f]{64}\s+\*?$([regex]::Escape($asset))\s*$" } |
            Select-Object -First 1
        if (-not $line) { throw "The release has no checksum for $asset. Nothing was installed." }

        Invoke-WebRequest -UseBasicParsing "$url/$asset" -OutFile $new
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $new).Hash
        if ($actual -ne $line.Substring(0, 64)) {
            throw 'The download does not match its checksum. Nothing was installed. Please try again.'
        }

        # Windows locks a running program, so stop the daemon and start it again.
        $running = @(Get-Process voicr -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target })
        if ($running) {
            Write-Host 'Stopping the running voicr ...'
            try { & $target send shutdown 2>&1 | Out-Null } catch { }
            $running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
            if ($running | Where-Object { -not $_.HasExited }) {
                throw 'voicr is still running. Quit it from its tray icon, then run this again.'
            }
        }

        if (Test-Path -LiteralPath $target) { Move-Item -Force -LiteralPath $target -Destination $old }
        try {
            Move-Item -LiteralPath $new -Destination $target
            $version = & $target --version
            if ($LASTEXITCODE -ne 0) { throw "the new voicr.exe does not start (exit code $LASTEXITCODE)" }
        } catch {
            if (Test-Path -LiteralPath $old) { Move-Item -Force -LiteralPath $old -Destination $target }
            throw "The update failed and the previous version was put back: $_"
        }
        Remove-Item -Force -LiteralPath $old -ErrorAction SilentlyContinue
    } finally {
        Remove-Item -Force -LiteralPath $new -ErrorAction SilentlyContinue
    }

    $entries = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ })
    if (($env:Path -split ';') -notcontains $dir) {
        if ($entries -notcontains $dir) {
            # Written through the registry API to keep entries like %USERPROFILE%\bin unexpanded.
            $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
            $raw = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $key.SetValue('Path', (@($raw.TrimEnd(';'), $dir) | Where-Object { $_ }) -join ';', 'ExpandString')
            $key.Close()
            # Setting any variable this way tells other programs that the environment changed.
            [Environment]::SetEnvironmentVariable('VOICR_INSTALLER', [NullString]::Value, 'User')
            Write-Host "Added $dir to your PATH. Other open terminals need a restart to see it."
        }
        $env:Path = "$env:Path;$dir"
    }

    Write-Host "Installed $version"
    if ($running) {
        # Started through the shell, so that the daemon does not hold on to the
        # output of whatever runs this script.
        $start = Start-Process -FilePath $target -ArgumentList 'daemon' -WindowStyle Hidden -PassThru
        $null = $start.Handle # without this, 5.1 does not report the exit code
        $start.WaitForExit()
        if ($start.ExitCode -ne 0) { throw 'voicr is installed but did not restart. Run: voicr daemon' }
        Write-Host 'Restarted voicr.'
    } else {
        Write-Host "Run 'voicr' to set it up, or 'voicr daemon' to start it in the background."
    }
}

Install-Voicr
