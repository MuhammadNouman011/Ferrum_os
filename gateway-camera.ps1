# Webcam pictures for Ferrum's face sign-in and Camera app, loaded by gateway.ps1
#
# Ferrum has no camera driver. When it wants a picture, a headless
# Edge or Chrome on this PC (its own empty profile, showing one local page)
# opens the webcam, and Ferrum gets small JPEG pictures of it:
#
#   /cam/frame          one 320 x 240 picture; the first one switches the camera on
#   /cam/frame?w=640    the same, 640 x 480
#   /cam/stop           switches the camera off
#
# Nothing is saved here and nothing leaves this PC. The camera also goes off by
# itself 4 seconds after the last picture. Requests need the X-Ferrum header,
# which web pages in a normal browser are not able to send to another site.

$camPort = 9340
$camProfile = Join-Path $env:TEMP "ferrum-camera-profile"
# extra browser switches, for testing with a video file instead of the webcam
$camFlags = if ($env:FERRUM_CAM_FLAGS) { $env:FERRUM_CAM_FLAGS -split "\|" } else { @() }
$script:camProc = $null
$script:camTab = $null

$camPage = @'
<!DOCTYPE html><meta charset="utf-8"><title>Ferrum camera</title><script>
let stream = null, video = null, last = 0;
const cv = document.createElement('canvas');
const cx = cv.getContext('2d');
function stop() { if (stream) stream.getTracks().forEach(t => t.stop()); stream = null; video = null; }
async function grab(W, H) {
  last = Date.now();
  if (!stream) {
    stream = await navigator.mediaDevices.getUserMedia({ video: { width: 640, height: 480 } });
    video = document.createElement('video'); video.muted = true; video.srcObject = stream;
    await video.play();
    await new Promise(r => setTimeout(r, 500));   // let the exposure settle
  }
  last = Date.now();
  const w = video.videoWidth, h = video.videoHeight, k = Math.max(W / w, H / h);
  if (cv.width !== W) { cv.width = W; cv.height = H; }
  cx.setTransform(-1, 0, 0, 1, W, 0);           // like a mirror
  cx.drawImage(video, (W - w * k) / 2, (H - h * k) / 2, w * k, h * k);
  return cv.toDataURL('image/jpeg', 0.85).split(',')[1];
}
setInterval(() => { if (stream && Date.now() - last > 4000) stop(); }, 1000);
</script>
'@

$script:rbSeq = 0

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

function Stop-Camera {
    if ($script:camTab) { try { $script:camTab.ws.Dispose() } catch {} }
    $script:camTab = $null
    if ($script:camProc -and -not $script:camProc.HasExited) { Stop-Process -Id $script:camProc.Id -Force -ErrorAction SilentlyContinue }
    $script:camProc = $null
}

# ends a camera browser left behind by a gateway that was closed
function Stop-OldCamera {
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe' OR Name='chrome.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*ferrum-camera-profile*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Start-Camera {
    if ($script:camTab -and $script:camTab.ws.State -eq [Net.WebSockets.WebSocketState]::Open) { return }
    Stop-Camera
    $exe = Find-RbExe
    if (-not $exe) { throw "The camera needs Microsoft Edge or Google Chrome on this PC" }
    New-Item -ItemType Directory -Force $camProfile | Out-Null
    $page = Join-Path $camProfile "camera.html"
    [IO.File]::WriteAllText($page, $camPage)
    # --use-fake-ui-for-media-stream answers the "may this page use the camera?" question
    $script:camProc = Start-Process $exe -PassThru -WindowStyle Hidden -ArgumentList (@(
        "--headless=new", "--remote-debugging-port=$camPort", "--user-data-dir=`"$camProfile`"",
        "--use-fake-ui-for-media-stream", "--mute-audio", "--no-first-run", "--no-default-browser-check",
        "--disable-extensions") + $camFlags + @("`"$(([Uri]$page).AbsoluteUri)`""))
    for ($i = 0; $i -lt 75; $i++) {
        try {
            $tab = @(Invoke-RestMethod "http://127.0.0.1:$camPort/json/list" -TimeoutSec 2) | ForEach-Object { $_ } |
                Where-Object { $_.type -eq "page" -and $_.url -like "file:*camera.html" } | Select-Object -First 1
            if ($tab) {
                $ws = New-Object Net.WebSockets.ClientWebSocket
                $ws.ConnectAsync([Uri]$tab.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
                $script:camTab = @{ ws = $ws }
                return
            }
        } catch {}
        Start-Sleep -Milliseconds 150
    }
    throw "The camera helper did not start"
}

function Invoke-CamRequest($ctx) {
    if ($ctx.Request.Headers["X-Ferrum"] -ne "1") {
        Send-Text $ctx 403 "text/plain" "Only Ferrum may use the camera" $null
        return
    }
    if ($ctx.Request.Url.AbsolutePath -eq "/cam/stop") {
        Stop-Camera
        Send-Text $ctx 200 "text/plain" "off" $null
        Write-Host "  camera off"
        return
    }
    if (-not $script:camTab) { Write-Host "  camera on" -ForegroundColor DarkYellow }
    Start-Camera
    $r = Invoke-Cdp $script:camTab "Runtime.evaluate" @{ expression = $(if ($ctx.Request.QueryString["w"] -eq "640") { "grab(640,480)" } else { "grab(320,240)" }); awaitPromise = $true; returnByValue = $true }
    if ($r.exceptionDetails) {
        $why = [string]$r.exceptionDetails.exception.description
        Stop-Camera
        if ($why -like "*NotFoundError*") { throw "No webcam found on this PC" }
        if ($why -like "*NotReadableError*") { throw "Another program is using the webcam" }
        if ($why -like "*NotAllowedError*") { throw "Windows does not allow the camera (Settings, Privacy, Camera)" }
        throw "The webcam did not start"
    }
    $jpg = [Convert]::FromBase64String([string]$r.result.value)
    $ctx.Response.StatusCode = 200
    $ctx.Response.ContentType = "image/jpeg"
    $ctx.Response.ContentLength64 = $jpg.Length
    $ctx.Response.OutputStream.Write($jpg, 0, $jpg.Length)
    $ctx.Response.OutputStream.Close()
}
