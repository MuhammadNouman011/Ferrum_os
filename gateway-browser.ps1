# Ferrum Browser "full web" renderer, loaded by gateway.ps1
#
# Ferrum's own HTML engine shows text and links only. For full pages (pictures,
# styles, JavaScript) the gateway runs Microsoft Edge or Google Chrome headless
# on this PC, with its own empty profile, and talks to it over the DevTools
# protocol on localhost. Ferrum asks for a page and gets back a JPEG of what is
# visible; clicks, scrolling and typing go back the same way.
#
#   /rb/open?tab=1&w=1600&h=900&url=...   open a page in Ferrum tab 1
#   /rb/frame?tab=1                       picture of the page as it is now
#   /rb/click?tab=1&x=..&y=..             click at a point of the page
#   /rb/wheel?tab=1&x=..&y=..&dy=..       scroll
#   /rb/scrollto?tab=1&y=..               jump to a scroll position
#   /rb/type?tab=1&t=...                  type text
#   /rb/key?tab=1&k=Enter                 press a key (Enter, Backspace, Tab, ...)
#   /rb/back, /rb/forward, /rb/reload     history
#   /rb/close?tab=1                       close the tab
#
# Every answer except close is a frame: six text lines (url, title, ready state,
# scroll position, page height, view height) followed by the JPEG bytes.

$rbPort = 9339
$rbProfile = Join-Path $env:TEMP "ferrum-browser-profile"
$script:rbProc = $null
$script:rbTabs = @{}
$script:rbSeq = 0

function Find-RbExe {
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} "Microsoft\Edge\Application\msedge.exe"),
        (Join-Path $env:ProgramFiles "Microsoft\Edge\Application\msedge.exe"),
        (Join-Path $env:ProgramFiles "Google\Chrome\Application\chrome.exe"),
        (Join-Path $env:LOCALAPPDATA "Google\Chrome\Application\chrome.exe")
    )
    foreach ($p in $candidates) { if ($p -and (Test-Path $p)) { return $p } }
    return $null
}

function Stop-RbBrowser {
    # also ends a renderer left behind by an earlier gateway run
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe' OR Name='chrome.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*ferrum-browser-profile*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($t in $script:rbTabs.Values) { try { $t.ws.Dispose() } catch {} }
    $script:rbTabs = @{}
    $script:rbProc = $null
}

function Start-RbBrowser {
    if ($script:rbProc -and -not $script:rbProc.HasExited) { return }
    Stop-RbBrowser
    $exe = Find-RbExe
    if (-not $exe) { throw "Full web pages need Microsoft Edge or Google Chrome on this PC" }
    Write-Host "  starting page renderer: $exe" -ForegroundColor DarkYellow
    $script:rbProc = Start-Process $exe -PassThru -WindowStyle Hidden -ArgumentList @(
        "--headless=new", "--remote-debugging-port=$rbPort", "--user-data-dir=`"$rbProfile`"",
        "--hide-scrollbars", "--mute-audio", "--no-first-run", "--no-default-browser-check",
        "--disable-extensions", "--disable-smooth-scrolling", "--lang=en-US", "about:blank")
    for ($i = 0; $i -lt 75; $i++) {
        try { Invoke-RestMethod "http://127.0.0.1:$rbPort/json/version" -TimeoutSec 2 | Out-Null; return } catch { Start-Sleep -Milliseconds 200 }
    }
    throw "The page renderer did not start"
}

# One DevTools command; returns its result (events that arrive meanwhile are skipped).
function Invoke-Cdp($t, [string]$method, $params) {
    $script:rbSeq++
    $id = $script:rbSeq
    if ($null -eq $params) { $params = @{} }
    $json = @{ id = $id; method = $method; params = $params } | ConvertTo-Json -Depth 8 -Compress
    $bytes = [Text.Encoding]::UTF8.GetBytes($json)
    $cts = New-Object Threading.CancellationTokenSource 30000
    $t.ws.SendAsync([ArraySegment[byte]]::new($bytes), [Net.WebSockets.WebSocketMessageType]::Text, $true, $cts.Token).Wait()
    $buf = New-Object byte[] 262144
    while ($true) {
        $ms = New-Object IO.MemoryStream
        do {
            $r = $t.ws.ReceiveAsync([ArraySegment[byte]]::new($buf), $cts.Token).Result
            $ms.Write($buf, 0, $r.Count)
        } while (-not $r.EndOfMessage)
        $text = [Text.Encoding]::UTF8.GetString($ms.ToArray())
        if ($text.StartsWith("{`"id`":$id,")) {
            $o = $text | ConvertFrom-Json
            if ($o.error) { throw ("{0}: {1}" -f $method, $o.error.message) }
            return $o.result
        }
    }
}

function Get-RbValue($t, [string]$js) {
    $r = Invoke-Cdp $t "Runtime.evaluate" @{ expression = $js; returnByValue = $true }
    return $r.result.value
}

function Get-RbTab([string]$tab, [int]$w, [int]$h) {
    Start-RbBrowser
    $t = $script:rbTabs[$tab]
    if ($t -and $t.ws.State -ne [Net.WebSockets.WebSocketState]::Open) { $t = $null }
    if (-not $t) {
        $target = Invoke-RestMethod -Method Put "http://127.0.0.1:$rbPort/json/new?about:blank" -TimeoutSec 10
        $ws = New-Object Net.WebSockets.ClientWebSocket
        $ws.ConnectAsync([Uri]$target.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
        $t = @{ ws = $ws; id = $target.id; w = 0; h = 0 }
        $script:rbTabs[$tab] = $t
    }
    if ($w -ge 200 -and $h -ge 150 -and ($t.w -ne $w -or $t.h -ne $h)) {
        Invoke-Cdp $t "Emulation.setDeviceMetricsOverride" @{ width = $w; height = $h; deviceScaleFactor = 1; mobile = $false } | Out-Null
        $t.w = $w
        $t.h = $h
    }
    return $t
}

# Waits until the document has been parsed (pictures may still be arriving).
function Wait-RbReady($t, [int]$ms) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $ms) {
        try { if ((Get-RbValue $t "document.readyState") -ne "loading") { return } } catch {}
        Start-Sleep -Milliseconds 150
    }
}

function Send-RbFrame($ctx, $t) {
    $meta = @("", "", "loading", 0, 0, 0)
    try {
        $m = Get-RbValue $t "JSON.stringify([location.href, document.title, document.readyState, Math.round(scrollY), Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0), innerHeight])"
        $meta = $m | ConvertFrom-Json
    } catch {}
    $shot = Invoke-Cdp $t "Page.captureScreenshot" @{ format = "jpeg"; quality = 72; optimizeForSpeed = $true }
    $jpg = [Convert]::FromBase64String($shot.data)
    $title = ([string]$meta[1]) -replace "[\r\n]+", " "
    $head = [Text.Encoding]::UTF8.GetBytes(("{0}`n{1}`n{2}`n{3}`n{4}`n{5}`n" -f $meta[0], $title, $meta[2], $meta[3], $meta[4], $meta[5]))
    $ctx.Response.StatusCode = 200
    $ctx.Response.ContentType = "application/x-ferrum-frame"
    $ctx.Response.ContentLength64 = $head.Length + $jpg.Length
    $ctx.Response.OutputStream.Write($head, 0, $head.Length)
    $ctx.Response.OutputStream.Write($jpg, 0, $jpg.Length)
    $ctx.Response.OutputStream.Close()
}

$rbKeys = @{
    Enter = 13; Backspace = 8; Tab = 9; Escape = 27; Delete = 46
    ArrowLeft = 37; ArrowUp = 38; ArrowRight = 39; ArrowDown = 40
    Home = 36; End = 35; PageUp = 33; PageDown = 34
}

function Send-RbKey($t, [string]$k) {
    $vk = $rbKeys[$k]
    if (-not $vk) { return }
    Invoke-Cdp $t "Input.dispatchKeyEvent" @{ type = "rawKeyDown"; key = $k; code = $k; windowsVirtualKeyCode = $vk } | Out-Null
    if ($k -eq "Enter") { Invoke-Cdp $t "Input.dispatchKeyEvent" @{ type = "char"; text = "`r"; key = "Enter"; windowsVirtualKeyCode = 13 } | Out-Null }
    Invoke-Cdp $t "Input.dispatchKeyEvent" @{ type = "keyUp"; key = $k; code = $k; windowsVirtualKeyCode = $vk } | Out-Null
}

function Invoke-RbRequest($ctx) {
    $q = $ctx.Request.QueryString
    $action = $ctx.Request.Url.AbsolutePath.Substring(4)
    $tab = if ($q["tab"]) { $q["tab"] } else { "0" }
    if ($action -eq "close") {
        $t = $script:rbTabs[$tab]
        if ($t) {
            try { Invoke-RestMethod "http://127.0.0.1:$rbPort/json/close/$($t.id)" -TimeoutSec 3 | Out-Null } catch {}
            try { $t.ws.Dispose() } catch {}
            $script:rbTabs.Remove($tab)
        }
        Send-Text $ctx 200 "text/plain" "closed" $null
        return
    }
    $t = Get-RbTab $tab ([int]$q["w"]) ([int]$q["h"])
    switch ($action) {
        "open" {
            Invoke-Cdp $t "Page.navigate" @{ url = $q["url"] } | Out-Null
            Wait-RbReady $t 9000
            Start-Sleep -Milliseconds 400
        }
        "click" {
            $x = [int]$q["x"]; $y = [int]$q["y"]
            Invoke-Cdp $t "Input.dispatchMouseEvent" @{ type = "mouseMoved"; x = $x; y = $y } | Out-Null
            foreach ($type in "mousePressed", "mouseReleased") {
                Invoke-Cdp $t "Input.dispatchMouseEvent" @{ type = $type; x = $x; y = $y; button = "left"; clickCount = 1 } | Out-Null
            }
            Start-Sleep -Milliseconds 350
            Wait-RbReady $t 6000
        }
        "wheel" {
            Invoke-Cdp $t "Input.dispatchMouseEvent" @{ type = "mouseWheel"; x = [int]$q["x"]; y = [int]$q["y"]; deltaX = 0; deltaY = [int]$q["dy"] } | Out-Null
            Start-Sleep -Milliseconds 60
        }
        "scrollto" { Get-RbValue $t ("window.scrollTo(0, {0}); 1" -f [int]$q["y"]) | Out-Null }
        "type" {
            foreach ($ch in ([string]$q["t"]).ToCharArray()) {
                Invoke-Cdp $t "Input.dispatchKeyEvent" @{ type = "keyDown"; text = [string]$ch; key = [string]$ch } | Out-Null
                Invoke-Cdp $t "Input.dispatchKeyEvent" @{ type = "keyUp"; key = [string]$ch } | Out-Null
            }
        }
        "key" {
            Send-RbKey $t $q["k"]
            if ($q["k"] -eq "Enter") { Start-Sleep -Milliseconds 400; Wait-RbReady $t 6000 }
        }
        "back" { Get-RbValue $t "history.back(); 1" | Out-Null; Start-Sleep -Milliseconds 500; Wait-RbReady $t 6000 }
        "forward" { Get-RbValue $t "history.forward(); 1" | Out-Null; Start-Sleep -Milliseconds 500; Wait-RbReady $t 6000 }
        "reload" { Invoke-Cdp $t "Page.reload" @{} | Out-Null; Start-Sleep -Milliseconds 300; Wait-RbReady $t 9000 }
        default { }
    }
    Send-RbFrame $ctx $t
}
