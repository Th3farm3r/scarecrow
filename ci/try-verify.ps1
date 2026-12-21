# Follows the download page's steps 2 and 3 on Windows, with the programs of a
# release archive: `scarecrow-release.exe` must be in it, and must check a list
# signed with a test key, read from a key file written as the page says. CI
# runs it in Windows PowerShell 5.1, which Windows 11 starts by default.
#
#   powershell -File ci/try-verify.ps1 <archive>
param([Parameter(Mandatory)] [string]$Archive)
$ErrorActionPreference = "Stop"

$work = Join-Path ([IO.Path]::GetTempPath()) "scarecrow-verify-$PID"
Expand-Archive -Force $Archive $work
$tool = Get-ChildItem -Recurse $work -Filter "scarecrow-release.exe" | Select-Object -First 1
if (-not $tool) {
    throw "scarecrow-release.exe is not in the archive: a Windows user could not check the signature."
}
Set-Location $work

# The Farmer's part: a test key, and a list of the archive signed with it.
$env:SCARECROW_PASSPHRASE = "a passphrase for this test"
& $tool.FullName create-key test.key test.pub
if ($LASTEXITCODE -ne 0) { throw "create-key failed" }
$name = Split-Path -Leaf $Archive
$hash = (Get-FileHash $Archive).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $work "SHA256SUMS"), "$hash  $name`n")
& $tool.FullName sign test.key SHA256SUMS
if ($LASTEXITCODE -ne 0) { throw "sign failed" }
Remove-Item Env:SCARECROW_PASSPHRASE
$key = (Get-Content test.pub).Trim()

# Step 2: the checksum, as Get-FileHash shows it, is the one in the list.
$listed = ((Get-Content SHA256SUMS) -split "  ")[0]
if ((Get-FileHash $Archive).Hash -ne $listed) { throw "Get-FileHash and the list differ" }

# Step 3, as the page writes it.
echo $key > scarecrow-release.pub
$bytes = [IO.File]::ReadAllBytes((Join-Path $work "scarecrow-release.pub"))
Write-Output "PowerShell $($PSVersionTable.PSVersion) wrote the key file beginning with bytes $($bytes[0]) $($bytes[1])."
$said = & $tool.FullName verify scarecrow-release.pub SHA256SUMS
if ($LASTEXITCODE -ne 0 -or $said -ne "Good signature.") {
    throw "the signature did not verify from a key file written by echo: $said"
}
Write-Output "verify: $said"

# A list changed by one letter must fail.
[IO.File]::WriteAllText((Join-Path $work "SHA256SUMS"), "$hash  $name.`n")
$ErrorActionPreference = "Continue"
& $tool.FullName verify scarecrow-release.pub SHA256SUMS
$code = $LASTEXITCODE
$ErrorActionPreference = "Stop"
if ($code -eq 0) { throw "a changed list verified" }
Write-Output "A changed list fails, as it must."
Set-Location $env:TEMP
Remove-Item -Recurse -Force $work
# GitHub ends the step with the last program's exit code, which was the
# failure above.
exit 0
