# Installs or updates SimpleWM for the current user. No admin rights needed.
#
#   irm https://raw.githubusercontent.com/ivanDsky/SimpleWM/main/scripts/install.ps1 | iex
#
# Downloads the latest build, installs SimpleWM.exe into
# %LOCALAPPDATA%\Programs\SimpleWM (or $env:SIMPLEWM_INSTALL_DIR), adds a
# Start menu shortcut and starts it. Run it again to update.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads crawl in Windows PowerShell
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $url = 'https://github.com/ivanDsky/SimpleWM/releases/download/latest/SimpleWM-windows.zip'
    $dir = if ($env:SIMPLEWM_INSTALL_DIR) { $env:SIMPLEWM_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\SimpleWM' }

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'SimpleWM needs 64-bit Windows 10 or 11.'
    }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('SimpleWM-' + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host 'Downloading SimpleWM...'
        $zip = Join-Path $tmp 'SimpleWM-windows.zip'
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $zip
        Expand-Archive -Path $zip -DestinationPath $tmp -Force

        $exe = Join-Path $dir 'SimpleWM.exe'
        $fresh = -not (Test-Path $exe)

        # Only one SimpleWM runs at a time; stop it so the file can be replaced.
        Get-Process -Name SimpleWM -ErrorAction SilentlyContinue | ForEach-Object {
            Stop-Process -Id $_.Id -Force
            $_.WaitForExit(5000) | Out-Null
        }

        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        Copy-Item -Path (Join-Path $tmp 'SimpleWM.exe') -Destination $exe -Force
        Unblock-File -Path $exe

        $programs = [Environment]::GetFolderPath('Programs')
        $shell = New-Object -ComObject WScript.Shell
        $link = $shell.CreateShortcut((Join-Path $programs 'SimpleWM.lnk'))
        $link.TargetPath = $exe
        $link.WorkingDirectory = $dir
        $link.Description = 'Snap windows into three slots'
        $link.Save()

        # First install: open Settings so the app is easy to find.
        if ($fresh) {
            Start-Process -FilePath $exe -ArgumentList '--settings'
        } else {
            Start-Process -FilePath $exe
        }
        Write-Host "SimpleWM is installed in $dir and running in the notification area."
    } finally {
        Remove-Item -Path $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}
