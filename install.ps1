# Installs Teiu Studio on Windows from its GitHub releases.
#
#   irm https://teiu.studio/install.ps1 | iex
#
# $env:TEIU_VERSION  version to install, such as 0.6.0 (default: the newest release)
#
# Everything runs inside one block, so a download cut short does not run half a
# script. It never calls exit, which would close the window it was pasted into.
# Kept in ASCII: it is read as text whatever the server says it is.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $repo = 'allangabrielrod/teiu-studio'

    # The machine's own architecture, also from an emulated PowerShell.
    $machine = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').PROCESSOR_ARCHITECTURE
    $arch = switch ($machine) {
        'AMD64' { 'x64' }
        'ARM64' { 'arm64' }
        default { throw "Teiu Studio is not built for $machine." }
    }

    # The installer would close it. A copy serving an assistant has no window.
    if (Get-Process teiu-studio -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 }) {
        throw 'Close Teiu Studio first, so nothing unsaved is lost.'
    }

    $version = "$env:TEIU_VERSION" -replace '^v', ''
    if (-not $version) {
        $releases = Invoke-RestMethod "https://api.github.com/repos/$repo/releases?per_page=1"
        $version = "$($releases[0].tag_name)" -replace '^v', ''
    }
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "'$version' is not a version." }

    $folder = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
    New-Item -ItemType Directory $folder | Out-Null
    try {
        $name = "teiu-studio_${version}_windows_$arch.exe"
        $base = "https://github.com/$repo/releases/download/v$version"
        $file = Join-Path $folder $name
        $sums = Join-Path $folder 'SHA256SUMS'
        Write-Host "Downloading $name"
        Invoke-WebRequest -UseBasicParsing "$base/$name" -OutFile $file
        Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile $sums

        $line = Get-Content $sums | Where-Object { ($_ -split '\s+\*?')[1] -eq $name }
        if (-not $line) { throw "$name is not listed in SHA256SUMS" }
        if ((Get-FileHash $file -Algorithm SHA256).Hash -ne ($line -split '\s+')[0]) {
            throw "the checksum of $name does not match"
        }

        # Silent: for this user, or over an installation made for everyone.
        Write-Host 'Installing'
        $setup = Start-Process $file -ArgumentList '/S' -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "The installer failed with exit code $($setup.ExitCode)." }
        Write-Host "Teiu Studio $version is installed. Open it from the Start menu."
    } finally {
        Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
    }
}
