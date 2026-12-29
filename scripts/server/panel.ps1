# Opens the management page of an OpenTMF server from your own computer (Windows). Guide: docs/SERVER.md
#
#   panel <user>@<server>          opens the page; leave this window open, Ctrl+C ends it
#   panel <user>@<server> code     prints a new one-time code first (asks for sudo on the server)
#   panel <user>@<server> --url    prints the address of the page instead of opening a browser
#
# It only uses the ssh of Windows, with its keys, questions and check of the server. Nothing is stored. Options for ssh,
# such as another port, belong into .ssh\config in your user folder.
$ErrorActionPreference = 'Stop'

function Show-Usage {
    Get-Content -LiteralPath $PSCommandPath -TotalCount 5 | ForEach-Object { $_ -replace '^# ?', '' }
    exit 2
}

if ($args.Count -lt 1) { Show-Usage }
$target = [string]$args[0]
# ssh would take a leading dash for an option; the rest is what names of users and machines are made of.
if ($target -notmatch '^[A-Za-z0-9_][A-Za-z0-9_.@:\[\]\-]*$') { Show-Usage }
$code = $false
$browser = $true
foreach ($word in @($args | Select-Object -Skip 1)) {
    switch ($word) {
        'code' { $code = $true }
        '--url' { $browser = $false }
        default { Show-Usage }
    }
}
if (-not (Get-Command ssh -ErrorAction SilentlyContinue)) {
    Write-Host 'Error: ssh is missing. Windows: Settings > System > Optional features > OpenSSH Client.'
    exit 1
}

$port = 0
foreach ($p in 23680..23699) {
    $l = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, $p)
    try { $l.ExclusiveAddressUse = $true; $l.Start(); $port = $p } catch {} finally { $l.Stop() }
    if ($port) { break }
}
if (-not $port) { Write-Host 'Error: no free port between 23680 and 23699'; exit 1 }

if ($code) {
    & ssh -t -- $target sudo /opt/opentmf/opentmf-server --tell /run/opentmf code
    if ($LASTEXITCODE -ne 0) { exit 1 }
}

$url = "http://127.0.0.1:$port/"
# Beside ssh, which needs the window for its questions.
$waiter = [powershell]::Create()
[void]$waiter.AddScript({
    param($Url, $Browser, $Ui)
    # Long enough to type a password.
    for ($i = 0; $i -lt 600; $i++) {
        try {
            $r = [System.Net.WebRequest]::Create($Url)
            $r.Proxy = $null
            $r.Timeout = 5000
            $r.GetResponse().Close()
            $Ui.WriteLine("The page is open at $Url")
            $Ui.WriteLine('Leave this window open. Ctrl+C ends the connection.')
            if ($Browser) { Start-Process $Url }
            return
        } catch { Start-Sleep -Milliseconds 500 }
    }
}).AddArgument($url).AddArgument($browser).AddArgument($Host.UI)
[void]$waiter.BeginInvoke()
try {
    & ssh -N -o ExitOnForwardFailure=yes -L "127.0.0.1:${port}:127.0.0.1:23680" -- $target
    if ($LASTEXITCODE -ne 0) { Write-Host 'The connection has ended (ssh said why above).'; exit 1 }
} finally {
    $waiter.Stop()
    $waiter.Dispose()
}
