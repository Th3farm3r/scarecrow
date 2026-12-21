# Starts the terminal programs of a Windows release archive as a double click
# does, in a console of their own, and takes a picture of each. Without
# arguments they end with their help, and must stay open until Enter is
# pressed, saying that they run in a terminal.
param([string]$Archive, [string]$Pictures)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Pictures | Out-Null
$work = Join-Path $env:RUNNER_TEMP "double-click"
Expand-Archive -Force $Archive $work
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

foreach ($name in "scarecrow-cli", "scarecrowd", "scarecrow-release") {
    $program = (Get-ChildItem -Recurse $work -Filter "$name.exe").FullName
    # A new console, as Explorer gives a program that is double-clicked. The
    # node gets a mistake to end with, as it would never end by itself.
    $process = if ($name -eq "scarecrowd") {
        Start-Process -FilePath $program -ArgumentList "--threads" -PassThru
    } else {
        Start-Process -FilePath $program -PassThru
    }
    Start-Sleep -Seconds 5
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $picture.Size)
    $picture.Save((Join-Path $Pictures "$name.png"))
    if ($process.HasExited) {
        throw "$name closed its window at once."
    }
    Stop-Process -Id $process.Id
    Write-Output "$name stays open in a console of its own."
}
