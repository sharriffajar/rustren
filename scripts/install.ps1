$ErrorActionPreference = "Stop"

$Repo = "sharriffajar/rustren"
$Asset = "rustren-windows-x86_64.zip"
$Url = "https://github.com/$Repo/releases/latest/download/$Asset"
$InstallDir = if ($env:RUSTREN_INSTALL_DIR) { $env:RUSTREN_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "rustren\bin" }

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rustren-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    Write-Host "Downloading $Asset from latest release..."
    Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
    Copy-Item -Path (Join-Path $TmpDir "rustren.exe") -Destination (Join-Path $InstallDir "rustren.exe") -Force

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (-not $UserPath) { $UserPath = "" }
    if ($UserPath -notlike "*$InstallDir*") {
        $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        $env:Path = "$env:Path;$InstallDir"
        Write-Host "Added $InstallDir to your user PATH (restart your terminal if needed)."
    }

    Write-Host "Installed rustren to $(Join-Path $InstallDir 'rustren.exe')"

    # Install companion 3D runtime (render_three.mjs, preview_three.mjs, three-kit, starter-mocap) if published in release
    $ShareDir = if ($env:RUSTREN_SHARE_DIR) { $env:RUSTREN_SHARE_DIR } else { Join-Path $env:LOCALAPPDATA "rustren\share" }
    $RuntimeUrl = "https://github.com/$Repo/releases/latest/download/rustren-runtime.tar.gz"
    try {
        $RtArchive = Join-Path $TmpDir "rustren-runtime.tar.gz"
        Invoke-WebRequest -Uri $RuntimeUrl -OutFile $RtArchive -UseBasicParsing
        New-Item -ItemType Directory -Path $ShareDir -Force | Out-Null
        tar -xzf $RtArchive -C $ShareDir
        Write-Host "Installed companion runtime to $ShareDir"
    } catch {
        # Best-effort: older releases (<= v0.7.0) did not bundle rustren-runtime.tar.gz
    }

    # Install agent skills for Claude Code / AI coding agents (disable with RUSTREN_NO_SKILLS=1)
    if ($env:RUSTREN_NO_SKILLS -ne "1") {
        try {
            $SkillDir = Join-Path $HOME ".claude\skills\rustren"
            $RawBase = "https://raw.githubusercontent.com/$Repo/main"
            New-Item -ItemType Directory -Path $SkillDir -Force | Out-Null
            Invoke-WebRequest -Uri "$RawBase/SKILL.md" -OutFile (Join-Path $SkillDir "SKILL.md") -UseBasicParsing

            $CoreDocs = @("REFERENCE.md", "HTML.md")
            $GenreList = @(
                "caption-clips", "dark-story", "editorial-data", "living-diorama",
                "lyric-video", "product-showcase", "reanimate", "retro-print",
                "simple-motion", "sketch-explainer", "stick-figure", "three-3d"
            )
            try {
                $ManifestPath = Join-Path $SkillDir "manifest.json"
                Invoke-WebRequest -Uri "$RawBase/skills/manifest.json" -OutFile $ManifestPath -UseBasicParsing
                $Manifest = Get-Content -Path $ManifestPath -Raw | ConvertFrom-Json
                if ($Manifest.core_skill.docs) { $CoreDocs = @($Manifest.core_skill.docs) }
                if ($Manifest.genre_skills) { $GenreList = @($Manifest.genre_skills | ForEach-Object { $_.name }) }
            } catch {
                # Fall back to bundled manifest list if offline/rate-limited
            }

            foreach ($Doc in $CoreDocs) {
                try {
                    Invoke-WebRequest -Uri "$RawBase/$Doc" -OutFile (Join-Path $SkillDir $Doc) -UseBasicParsing
                } catch {}
            }

            $InstalledCount = 0
            foreach ($Genre in $GenreList) {
                $SubDir = Join-Path $SkillDir "skills\$Genre"
                $TopDir = Join-Path $HOME ".claude\skills\$Genre"
                $GUrl = "$RawBase/skills/$Genre/SKILL.md"
                New-Item -ItemType Directory -Path $SubDir -Force | Out-Null
                New-Item -ItemType Directory -Path $TopDir -Force | Out-Null
                Invoke-WebRequest -Uri $GUrl -OutFile (Join-Path $SubDir "SKILL.md") -UseBasicParsing
                Copy-Item -Path (Join-Path $SubDir "SKILL.md") -Destination (Join-Path $TopDir "SKILL.md") -Force
                $InstalledCount++
            }
            Write-Host "Installed agent skills to $SkillDir (+ $InstalledCount genre skills from skills/manifest.json)"
        } catch {
            # Best-effort; do not fail binary install if offline/rate-limited
        }
    }
    if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
        Write-Host ""
        Write-Host "Note: ffmpeg was not found in PATH (required for MP4 encoding)."
        Write-Host "  winget install Gyan.FFmpeg"
    }

    & (Join-Path $InstallDir "rustren.exe") --version
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
