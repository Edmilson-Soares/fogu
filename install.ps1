# Installs Fogu on Windows: downloads the compiler of the latest release, checks it, and adds it to your PATH.
#
#   powershell -c "iex (irm https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.ps1)"
#   $env:FOGU_VERSION = "0.9.1"; iex (irm https://raw.githubusercontent.com/Edmilson-Soares/fogu/main/install.ps1)
#   .\install.ps1 -Dir D:\tools\fogu      another folder (the default is %USERPROFILE%\.fogu\bin)
#   .\install.ps1 -NoPath               does not change the PATH
#   .\install.ps1 -Uninstall
#
# It writes only to that folder (fogu.exe, and its notices fogu-LICENSE.txt and fogu-THIRD_PARTY_LICENSES.txt) and
# to the PATH of your user. To update, run it again.
param([string]$Dir = "", [switch]$NoPath, [switch]$Uninstall)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$repo = "Edmilson-Soares/fogu"
if (-not $Dir) { $Dir = if ($env:FOGU_INSTALL) { $env:FOGU_INSTALL } else { Join-Path $env:USERPROFILE ".fogu\bin" } }
$exe = Join-Path $Dir "fogu.exe"

function Get-UserPath {
    $path = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($path) { @($path.Split(";") | Where-Object { $_ }) } else { @() }
}

# Windows says 225 or 226 when the antivirus does not let a file be read or run. In that case the file is gone, or stays closed.
function Test-Blocked($problem) {
    for ($e = $problem.Exception; $e; $e = $e.InnerException) {
        if (($e.HResult -band 0xffff) -in 225, 226 -or $e.NativeErrorCode -in 225, 226) { return $true }
    }
    $false
}
function Stop-Blocked($version, $url) {
    throw @"
the antivirus of this computer did not let Fogu $version be installed.
The file came from $url and its SHA-256 is the published one. It has no digital signature yet, and an antivirus may distrust a new program for that.
What you can do:
  - see what it says: Windows Security > Virus & threat protection > Protection history
  - if it is Microsoft Defender, tell Microsoft that the file is wrongly detected: https://www.microsoft.com/wdsi/filesubmission
  - tell us the name of the threat that it shows: https://github.com/$repo/issues
On a computer of a company or a school, ask who looks after it. You do not have to turn the antivirus off.
"@
}

if ($Uninstall) {
    if (Test-Path $exe) { Remove-Item $exe -Force; Write-Host "removed $exe" }
    foreach ($notice in "LICENSE", "THIRD_PARTY_LICENSES") { Remove-Item (Join-Path $Dir "fogu-$notice.txt") -Force -ErrorAction SilentlyContinue }
    $rest = @(Get-UserPath | Where-Object { $_.TrimEnd("\") -ne $Dir.TrimEnd("\") })
    [Environment]::SetEnvironmentVariable("Path", ($rest -join ";"), "User")
    Write-Host "removed $Dir from the PATH"
    return
}

if (-not [Environment]::Is64BitOperatingSystem) { throw "there is no Fogu for 32-bit Windows" }
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$version = if ($env:FOGU_VERSION) { $env:FOGU_VERSION.TrimStart("v") } else { "" }
if (-not $version) {
    # the newest one, also if it is a beta
    try {
        $releases = @(Invoke-RestMethod "https://api.github.com/repos/$repo/releases?per_page=1" -UseBasicParsing | ForEach-Object { $_ })
        if ($releases.Count -gt 0) { $version = $releases[0].tag_name.TrimStart("v") }
    } catch {
        # the API answers a limited number of times to each network; the feed has no limit
        $feed = (Invoke-WebRequest "https://github.com/$repo/releases.atom" -UseBasicParsing).Content
        if ($feed -is [byte[]]) { $feed = [Text.Encoding]::UTF8.GetString($feed) }
        # it also has the tags whose files are not there yet: the newest one with files
        foreach ($found in [regex]::Matches($feed, '/releases/tag/v([0-9A-Za-z.-]+)"') | Select-Object -First 5) {
            $v = $found.Groups[1].Value
            try {
                Invoke-WebRequest "https://github.com/$repo/releases/download/v$v/SHA256SUMS" -UseBasicParsing | Out-Null
                $version = $v
                break
            } catch { }
        }
    }
    if (-not $version) { throw "there is no release yet" }
}
if ($version -notmatch '^[0-9A-Za-z.-]+$') { throw "invalid version: $version" }

$name = "fogu-$version-windows-x86_64"
$url = "https://github.com/$repo/releases/download/v$version"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("fogu-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "downloading Fogu $version for windows x86_64"
    $zip = Join-Path $tmp "$name.zip"
    $sums = Join-Path $tmp "SHA256SUMS"
    Invoke-WebRequest "$url/$name.zip" -OutFile $zip -UseBasicParsing
    Invoke-WebRequest "$url/SHA256SUMS" -OutFile $sums -UseBasicParsing
    $line = Get-Content $sums | Where-Object { ($_ -split '\s+')[1] -in "$name.zip", "*$name.zip" } | Select-Object -First 1
    $expected = if ($line) { ($line -split '\s+')[0] } else { "none" }
    $actual = (Get-FileHash $zip -Algorithm SHA256).Hash
    if ($actual -ne $expected) { throw "the file is not the published one (sha256 $actual, expected $expected)" }

    $new = Join-Path $tmp "$name\fogu.exe"
    # it runs here first: if it cannot, the Fogu that is installed stays as it is
    try {
        Expand-Archive $zip -DestinationPath $tmp
        $runs = & $new --version
    } catch {
        if (Test-Blocked $_) { Stop-Blocked $version $url }
        # Expand-Archive hides the reason, and what was unpacked may be gone a moment later
        if (-not (Test-Path $new)) { Stop-Blocked $version $url }
        throw
    }
    if ($LASTEXITCODE -ne 0) { throw "Fogu $version does not run on this system" }
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    # Fogu 0.8, another program with the same name, says only its version
    if ((Test-Path $exe) -and ("$(& $exe --version)" -match '^0\.[0-8]\.')) {
        Move-Item $exe (Join-Path $Dir "fogu-0.8.exe") -Force
        Write-Host "kept the Fogu that was there as fogu-0.8.exe"
    }
    # an executable that is running cannot be replaced, but it can have another name
    if (Test-Path $exe) {
        Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue
        Move-Item $exe "$exe.old" -Force
    }
    try {
        Copy-Item $new $exe
        $installed = & $exe --version
        if ($LASTEXITCODE -ne 0) { throw "Fogu $version does not run in $Dir" }
    } catch {
        # what was there comes back
        if (Test-Path "$exe.old") {
            Remove-Item $exe -Force -ErrorAction SilentlyContinue
            Move-Item "$exe.old" $exe -Force
        }
        if ((Test-Blocked $_) -or -not (Test-Path $new)) { Stop-Blocked $version $url }
        throw
    }
    # the notices that have to go with the compiler and with the programs that it makes
    foreach ($notice in "LICENSE", "THIRD_PARTY_LICENSES") {
        $from = Join-Path $tmp "$name\$notice"
        if (Test-Path $from) { Copy-Item $from (Join-Path $Dir "fogu-$notice.txt") -Force }
    }
    Remove-Item "$exe.old" -Force -ErrorAction SilentlyContinue
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "installed $exe ($installed)"

if (-not (Get-Command gcc, clang -ErrorAction SilentlyContinue)) {
    Write-Host "note: 'fogu build' also needs a C compiler: winget install BrechtSanders.WinLibs.POSIX.UCRT"
}
function Same($a, $b) { [Environment]::ExpandEnvironmentVariables($a).TrimEnd("\") -eq $b.TrimEnd("\") }
if (-not $NoPath) {
    # first in the PATH of the user: another fogu there, such as Fogu 0.8 in AppData\Local\Fogu\bin, would win
    $all = @(Get-UserPath)
    $rest = @($all | Where-Object { -not (Same $_ $Dir) })
    if ($all.Count -eq 0 -or -not (Same $all[0] $Dir)) {
        [Environment]::SetEnvironmentVariable("Path", ((@($Dir) + $rest) -join ";"), "User")
        if ($rest.Count -eq $all.Count) { Write-Host "added $Dir to the PATH: open a new terminal" }
        else { Write-Host "moved $Dir to the front of the PATH: open a new terminal" }
    }
    $env:Path = (@($Dir) + @($env:Path -split ";" | Where-Object { $_ -and -not (Same $_ $Dir) })) -join ";"
}
# the fogu that a new terminal finds: the PATH of the system comes before that of the user
$first = $null
$search = ([Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")) -split ";"
foreach ($d in $search) {
    if (-not $d) { continue }
    $d = [Environment]::ExpandEnvironmentVariables($d)
    foreach ($n in "fogu.exe", "fogu.cmd", "fogu.bat") {
        if (Test-Path -LiteralPath (Join-Path $d $n)) { $first = Join-Path $d $n; break }
    }
    if ($first) { break }
}
if ($first -and -not (Same (Split-Path $first) $Dir)) {
    $other = try { "$(& $first --version 2>$null)" } catch { "unknown version" }
    Write-Host ""
    Write-Host "note: a new terminal will run another fogu first: $first ($other)"
    Write-Host "      It is in the PATH of the system, which comes before the PATH of your user. It was not changed."
    Write-Host "      To run ${version}: & `"$exe`" --version"
    Write-Host "      To make it the default, put $Dir before $(Split-Path $first) in the PATH of the system (as administrator)."
} elseif ($NoPath) {
    Write-Host "try: & `"$exe`" --version"
} else {
    Write-Host "try: fogu --version"
}
