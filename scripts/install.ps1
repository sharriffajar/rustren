$ErrorActionPreference = "Stop"

$Repo = "sharriffajar/rustren"
$Asset = "rustren-windows-x86_64.zip"
$InstallDir = if ($env:RUSTREN_INSTALL_DIR) { $env:RUSTREN_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "rustren\bin" }

function Resolve-ReleaseTag {
    if ($env:RUSTREN_VERSION) {
        if ($env:RUSTREN_VERSION.StartsWith("v")) { return $env:RUSTREN_VERSION }
        return "v$($env:RUSTREN_VERSION)"
    }
    $Req = [System.Net.HttpWebRequest]::Create("https://github.com/$Repo/releases/latest")
    $Req.AllowAutoRedirect = $true
    $Req.UserAgent = "rustren-installer"
    $Resp = $Req.GetResponse()
    try {
        $FinalUri = $Resp.ResponseUri.AbsoluteUri.TrimEnd('/')
    } finally {
        $Resp.Close()
    }
    $Tag = ($FinalUri -split '/')[-1]
    if (-not $Tag -or $Tag -eq "latest" -or $Tag -eq "releases") {
        throw "Failed to resolve latest release tag from GitHub."
    }
    return $Tag
}

function Verify-Sha256 {
    param(
        [string]$FilePath,
        [string]$AssetName,
        [string]$SumsPath
    )
    $Expected = $null
    foreach ($Line in Get-Content -Path $SumsPath) {
        $Parts = ($Line.Trim() -split '\s+')
        if ($Parts.Length -ge 2) {
            $Name = $Parts[1].TrimStart('*')
            if ($Name -eq $AssetName) {
                $Expected = $Parts[0].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $Expected) {
        throw "Checksum entry not found for $AssetName in SHA256SUMS.txt."
    }
    $Actual = (Get-FileHash -Path $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "SHA-256 verification failed for $AssetName (expected $Expected, got $Actual)."
    }
}

$Tag = Resolve-ReleaseTag
$ReleaseBase = "https://github.com/$Repo/releases/download/$Tag"
$Url = "$ReleaseBase/$Asset"

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rustren-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    Write-Host "Downloading $Asset ($Tag)..."
    Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing

    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"
    $HasSums = $false
    try {
        Invoke-WebRequest -Uri "$ReleaseBase/SHA256SUMS.txt" -OutFile $SumsPath -UseBasicParsing
        $HasSums = $true
    } catch {
        # Older releases without SHA256SUMS.txt
    }
    if ($HasSums) {
        Verify-Sha256 -FilePath $ZipPath -AssetName $Asset -SumsPath $SumsPath
        Write-Host "Verified SHA-256 checksum for $Asset"
    }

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

    Write-Host "Installed rustren $Tag to $(Join-Path $InstallDir 'rustren.exe')"

    # Install release-pinned agent skills for Claude Code / AI coding agents (disable with RUSTREN_NO_SKILLS=1)
    if ($env:RUSTREN_NO_SKILLS -ne "1") {
        try {
            $SkillDir = Join-Path $HOME ".claude\skills\rustren"
            New-Item -ItemType Directory -Path $SkillDir -Force | Out-Null
            $InstalledFromBundle = $false

            # Prefer the SHA-256 verified release runtime archive when tar is available
            if (Get-Command tar -ErrorAction SilentlyContinue) {
                try {
                    $RuntimeAsset = "rustren-runtime.tar.gz"
                    $RuntimeTar = Join-Path $TmpDir $RuntimeAsset
                    $RuntimeDir = Join-Path $TmpDir "runtime"
                    Invoke-WebRequest -Uri "$ReleaseBase/$RuntimeAsset" -OutFile $RuntimeTar -UseBasicParsing
                    if ($HasSums) {
                        Verify-Sha256 -FilePath $RuntimeTar -AssetName $RuntimeAsset -SumsPath $SumsPath
                    }
                    New-Item -ItemType Directory -Path $RuntimeDir -Force | Out-Null
                    & tar -xzf $RuntimeTar -C $RuntimeDir
                    if (Test-Path (Join-Path $RuntimeDir "SKILL.md")) {
                        Copy-Item -Path (Join-Path $RuntimeDir "SKILL.md") -Destination (Join-Path $SkillDir "SKILL.md") -Force
                        if (Test-Path (Join-Path $RuntimeDir "REFERENCE.md")) {
                            Copy-Item -Path (Join-Path $RuntimeDir "REFERENCE.md") -Destination (Join-Path $SkillDir "REFERENCE.md") -Force
                        }
                        $GenreList = @("lyric-video")
                        $ManifestSrc = Join-Path $RuntimeDir "skills\manifest.json"
                        if (Test-Path $ManifestSrc) {
                            Copy-Item -Path $ManifestSrc -Destination (Join-Path $SkillDir "manifest.json") -Force
                            $Manifest = Get-Content -Path $ManifestSrc -Raw | ConvertFrom-Json
                            if ($Manifest.genre_skills) { $GenreList = @($Manifest.genre_skills | ForEach-Object { $_.name }) }
                        }
                        $InstalledCount = 0
                        foreach ($Genre in $GenreList) {
                            $SrcSkill = Join-Path $RuntimeDir "skills\$Genre\SKILL.md"
                            if (Test-Path $SrcSkill) {
                                $SubDir = Join-Path $SkillDir "skills\$Genre"
                                $TopDir = Join-Path $HOME ".claude\skills\$Genre"
                                New-Item -ItemType Directory -Path $SubDir -Force | Out-Null
                                New-Item -ItemType Directory -Path $TopDir -Force | Out-Null
                                Copy-Item -Path $SrcSkill -Destination (Join-Path $SubDir "SKILL.md") -Force
                                Copy-Item -Path $SrcSkill -Destination (Join-Path $TopDir "SKILL.md") -Force
                                $InstalledCount++
                            }
                        }
                        $InstalledFromBundle = $true
                        Write-Host "Installed verified agent skills ($Tag) to $SkillDir (+ $InstalledCount genre skills from skills/manifest.json)"
                    }
                } catch {
                    # Fall back to tag-pinned raw GitHub files below
                }
            }

            if (-not $InstalledFromBundle) {
                $RawBase = "https://raw.githubusercontent.com/$Repo/$Tag"
                Invoke-WebRequest -Uri "$RawBase/SKILL.md" -OutFile (Join-Path $SkillDir "SKILL.md") -UseBasicParsing

                $CoreDocs = @("REFERENCE.md")
                $GenreList = @("lyric-video")
                try {
                    $ManifestPath = Join-Path $SkillDir "manifest.json"
                    Invoke-WebRequest -Uri "$RawBase/skills/manifest.json" -OutFile $ManifestPath -UseBasicParsing
                    $Manifest = Get-Content -Path $ManifestPath -Raw | ConvertFrom-Json
                    if ($Manifest.core_skill.docs) { $CoreDocs = @($Manifest.core_skill.docs) }
                    if ($Manifest.genre_skills) { $GenreList = @($Manifest.genre_skills | ForEach-Object { $_.name }) }
                } catch {
                    # Fall back to core docs only if offline/rate-limited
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
                Write-Host "Installed agent skills ($Tag) to $SkillDir (+ $InstalledCount genre skills from skills/manifest.json)"
            }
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
