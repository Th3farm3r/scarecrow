# catch-up-check.ps1: how long a fresh node takes to catch up on this PC,
# once with the computer idle and once with every core kept busy by another
# program. It tries the node of the first update, scarecrowd.exe beside this
# script. Nothing is installed.
#
# Close the wallet first if it runs (tray icon, "Stop and close"), then
#     powershell -ExecutionPolicy Bypass -File .\catch-up-check.ps1
#
# The result is catch-up-result.txt, beside this script and on the Desktop.
# The node gets a new folder of its own, which is deleted at the end. The
# wallet's own folder is not touched.
# -LimitMinutes ends each measurement that takes longer.
param([int]$LimitMinutes = 45)

$ErrorActionPreference = 'Stop'
$node = Join-Path $PSScriptRoot 'scarecrowd.exe'
$report = Join-Path $PSScriptRoot 'catch-up-result.txt'
$lines = @("catch-up check, $((Get-Date).ToUniversalTime().ToString('yyyy-MM-dd HH:mm')) UTC")

function Save {
    $lines | Set-Content -Path $report -Encoding utf8
    Copy-Item $report ([Environment]::GetFolderPath('Desktop')) -Force -ErrorAction SilentlyContinue
}

function Ask($cookie, $method) {
    $body = @{ jsonrpc = '2.0'; id = 1; method = $method; params = @{} } | ConvertTo-Json
    $answer = Invoke-RestMethod -Uri 'http://127.0.0.1:28291' -Method Post -Body $body `
        -ContentType 'application/json' -Headers @{ Authorization = "Bearer $cookie" } -TimeoutSec 10
    return $answer.result
}

function CatchUp($name) {
    $data = Join-Path $env:TEMP "scarecrow-catch-up-$name"
    if (Test-Path $data) { Remove-Item -Recurse -Force $data }
    New-Item -ItemType Directory -Path $data | Out-Null
    # The node's own output, kept on this PC after the run, in case it is needed. Don't send it.
    $log = Join-Path $env:TEMP "scarecrow-catch-up-$name.log"
    $started = Get-Date
    $process = Start-Process -FilePath $node -PassThru -NoNewWindow `
        -ArgumentList @('--data-dir', "`"$data`"", '--listen', '127.0.0.1:28290', '--rpc-bind', '127.0.0.1:28291') `
        -RedirectStandardError $log -RedirectStandardOutput "$log.out"
    $target = $null; $peersAt = $null; $result = $null; $looks = 0
    try {
        while (((Get-Date) - $started).TotalMinutes -lt $LimitMinutes) {
            Start-Sleep -Seconds 1
            if ($process.HasExited) { return "$name`: the node stopped by itself (its output: scarecrow-catch-up-$name.log in TEMP)" }
            $cookieFile = Join-Path $data 'rpc-cookie'
            if (-not (Test-Path $cookieFile)) { continue }
            $cookie = (Get-Content $cookieFile -Raw).Trim()
            try { $info = Ask $cookie 'get_info'; $peers = @(Ask $cookie 'get_peers') } catch { continue }
            if ($null -eq $target -and $peers.Count -gt 0) {
                $target = ($peers | Measure-Object -Property block_height -Maximum).Maximum
                $peersAt = ((Get-Date) - $started).TotalSeconds
                Write-Host "$name`: first peer after $([math]::Round($peersAt)) s, catching up to block $target"
            }
            $height = $info.best_block.height
            if ($null -ne $target -and $height -ge $target -and -not $info.syncing) {
                $process.Refresh()
                $result = "{0}: {6} caught up to block {1} (share {2}) in {3} s; first peer after {4} s; node processor time {5} s" -f `
                    $name, $height, $info.best_share.height, [math]::Round(((Get-Date) - $started).TotalSeconds), `
                    [math]::Round($peersAt), [math]::Round($process.TotalProcessorTime.TotalSeconds), $info.version
                break
            }
            $looks++
            if ($looks % 15 -eq 0) { Write-Host "$name`: block $height of $target, syncing $($info.syncing)" }
        }
        if ($null -eq $result) { $result = "$name`: not caught up after $LimitMinutes minutes (block $height of $target)" }
    } finally {
        if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.WaitForExit()
        Start-Sleep -Seconds 2
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
    }
    Write-Host $result
    return $result
}

$busy = @()
try {
    if (-not (Test-Path $node)) { throw "scarecrowd.exe is not beside this script. Extract the whole zip first." }
    Unblock-File $node
    if (Get-Process scarecrowd -ErrorAction SilentlyContinue) {
        throw "A node is running. Close the wallet with its tray icon, 'Stop and close', and run this again."
    }
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    $logical = [Environment]::ProcessorCount
    $lines += "processor: $($cpu.Name.Trim()), $($cpu.NumberOfCores) cores, $logical threads"
    $lines += "memory: $([math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)) GB"
    $lines += "node: $((Get-FileHash $node).Hash.Substring(0, 16))"

    $lines += CatchUp 'idle'
    Save
    Start-Sleep -Seconds 30

    # Every logical processor kept busy by a program of normal priority.
    for ($i = 0; $i -lt $logical; $i++) {
        $busy += Start-Process -FilePath 'powershell.exe' -PassThru -WindowStyle Hidden `
            -ArgumentList @('-NoProfile', '-Command', 'while ($true) { $x = [math]::Sqrt(12345) }')
    }
    Start-Sleep -Seconds 5
    $lines += CatchUp 'busy'
} catch {
    $lines += "stopped by an error: $($_.Exception.Message)"
} finally {
    foreach ($p in $busy) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    Save
}
Write-Host ""
Write-Host "Done. The result is catch-up-result.txt, also on the Desktop."
