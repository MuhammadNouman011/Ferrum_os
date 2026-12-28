# Ferrum HTTPS gateway
#
# Ferrum OS speaks plain HTTP over its own TCP/IP stack, but most websites
# need HTTPS (TLS encryption). This small helper runs on the host PC and
# fetches https:// pages for Ferrum Browser:
#
#   Ferrum (10.0.2.15) --HTTP--> 10.0.2.2:8090 (= this PC) --HTTPS--> website
#
# It only listens on localhost, needs no admin rights and nothing to install.
# Ferrum.bat starts it automatically. Run it by hand with:
#   powershell -ExecutionPolicy Bypass -File gateway.ps1

$ErrorActionPreference = "Continue"
$port = 8090
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.SecurityProtocolType]::Tls13
} catch {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
}

$listener = New-Object System.Net.HttpListener
$listener.Prefixes.Add("http://localhost:$port/")
try {
    $listener.Start()
} catch {
    Write-Host "Ferrum gateway: port $port is busy (already running?)" -ForegroundColor Yellow
    exit 0
}
Write-Host "Ferrum HTTPS gateway listening on port $port (close this window to stop it)" -ForegroundColor DarkYellow

# chat room shared by every Ferrum and by http://localhost:8090/chat
$chat = New-Object System.Collections.ArrayList
$chatId = 0
$chatPage = @'
<!DOCTYPE html><html><head><meta charset="utf-8"><title>Ferrum Chat</title>
<style>body{font-family:Segoe UI,system-ui,sans-serif;background:#16181d;color:#e8e6e3;margin:0;display:flex;flex-direction:column;height:100vh}
header{padding:16px 24px;background:#1f232b;font-size:18px;font-weight:600}header span{color:#9aa1b2;font-weight:400;font-size:13px;margin-left:10px}
#log{flex:1;overflow:auto;padding:16px 24px}.m{margin:8px 0;max-width:640px}.m b{color:#ffa552;margin-right:8px}.m i{color:#7d8496;font-style:normal;font-size:12px;margin-left:8px}
form{display:flex;gap:8px;padding:14px 24px;background:#1f232b}input{background:#2a2f3a;border:1px solid #3a4150;color:#fff;border-radius:8px;padding:10px;font-size:15px}
#t{flex:1}button{background:#ffa552;border:0;border-radius:8px;padding:0 20px;font-weight:600;cursor:pointer}</style></head><body>
<header>Ferrum Chat<span>everyone on this PC: every running Ferrum and this page</span></header><div id="log"></div>
<form onsubmit="send();return false"><input id="n" value="Windows" size="10" aria-label="Your name"><input id="t" placeholder="Type a message" aria-label="Message" autofocus><button>Send</button></form>
<script>let since=0;const log=document.getElementById('log');
function esc(s){return s.replace(/[&<>]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;'}[c]))}
async function poll(){try{const r=await fetch('/chat/poll?since='+since);const t=await r.text();for(const l of t.split('\n')){if(!l)continue;const [id,time,name,text]=l.split('\t');since=Math.max(since,+id);
log.insertAdjacentHTML('beforeend','<div class="m"><b>'+esc(name)+'</b>'+esc(text)+'<i>'+time+'</i></div>');log.scrollTop=log.scrollHeight}}catch(e){}setTimeout(poll,1000)}
function send(){const t=document.getElementById('t');if(!t.value.trim())return;fetch('/chat/send?name='+encodeURIComponent(document.getElementById('n').value)+'&text='+encodeURIComponent(t.value));t.value=''}
poll()</script></body></html>
'@

$agent = "Mozilla/5.0 (compatible; FerrumBrowser/0.1; +https://github.com/MuhammadNouman011/Ferrum_os)"

function Send-Text($ctx, [int]$status, [string]$contentType, [string]$body, [string]$finalUrl) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($body)
    $ctx.Response.StatusCode = $status
    $ctx.Response.ContentType = $contentType
    if ($finalUrl) { $ctx.Response.Headers.Add("X-Final-Url", $finalUrl) }
    $ctx.Response.ContentLength64 = $bytes.Length
    $ctx.Response.OutputStream.Write($bytes, 0, $bytes.Length)
    $ctx.Response.OutputStream.Close()
}

# Ferrum AI asks a free online language model (Pollinations, no account or key)
# through this helper. Only the question and the last few chat lines are sent.
# The model may end its answer with one "DO:" line; the kernel checks it against a
# short list of harmless things (kernel/src/ai.rs) and ignores anything else.
$aiSystem = "You are Ferrum AI, the assistant built into Ferrum OS, an x86-64 operating system written from scratch in Rust " +
    "(preemptive scheduler, paging, its own TCP/IP stack, web browser, firewall). Answer clearly and helpfully. " +
    "You may use **bold**, ## headings, lists with - or 1. and ``` code blocks; no tables, links, emoji or LaTeX. " +
    "Keep answers under 170 words unless asked for more. If the user writes in Roman Urdu, answer in Roman Urdu. " +
    "Only when the user asks you to do something on the computer, say it in one short sentence and end with one last line, exactly one of: " +
    "DO: open APP (terminal files browser notes calculator paint games clock weather settings tasks lab security network music chat camera) | " +
    "DO: run CMD (ps mem uptime date ls banker disksim memalloc pagesim philo) | DO: search WORDS | DO: view windows | DO: view mac | DO: view ferrum | " +
    "DO: light | DO: dark | DO: clock 12 | DO: clock 24 | DO: background | DO: lock. If a request needs an app, choose the best one yourself and open it, do not ask back (drawing: DO: open paint). For a question, never write a DO line."

function Ask-AI([string]$q, [string]$ctx) {
    # the service answers 404 to addresses that contain program code, so the lines from
    # before lose their brackets and slashes, and the question too if it is refused
    $code = '[^\w\s.,:!?''"()+*=%-]'
    $ctx = $ctx -replace $code, " "
    $prompt = $q
    if ($ctx) { $prompt = "Conversation so far:`n$ctx`n`nUser: $q" }
    if ($prompt.Length -gt 1800) { $prompt = $prompt.Substring($prompt.Length - 1800) }
    for ($try = 1; ; $try++) {
        $u = "https://text.pollinations.ai/" + [Uri]::EscapeDataString($prompt) +
             "?model=openai&private=true&system=" + [Uri]::EscapeDataString($aiSystem)
        try {
            $r = Invoke-WebRequest -Uri $u -UseBasicParsing -UserAgent $agent -TimeoutSec 20
            break
        } catch {
            $status = [int]$_.Exception.Response.StatusCode
            if ($try -ge 4 -or $status -notin 404, 429, 503) { throw }
            # 503 and 429: the free service is busy for a moment
            if ($status -eq 404) { $prompt = $prompt -replace $code, " " } else { Start-Sleep -Milliseconds 1800 }
        }
    }
    $t = [string]$r.Content
    return $t.Trim()
}

# full web pages through a headless Edge/Chrome (see gateway-browser.ps1)
. (Join-Path $PSScriptRoot "gateway-browser.ps1")
Start-RbBrowser $listener
# webcam pictures for face sign-in and the Camera app (see gateway-camera.ps1)
. (Join-Path $PSScriptRoot "gateway-camera.ps1")
Stop-OldCamera

try {
while ($listener.IsListening) {
    $ctx = [FerrumWeb]::Next()
    if ($ctx.Request.Url.AbsolutePath.StartsWith("/cam/")) {
        try {
            Invoke-CamRequest $ctx
        } catch {
            $why = $_.Exception.GetBaseException().Message
            Write-Host "  camera: $why" -ForegroundColor Red
            try { Send-Text $ctx 503 "text/plain" $why $null } catch {}
        }
        continue
    }
    # ---- chat relay: every Ferrum (and a browser on this PC) shares one room ----
    $path = $ctx.Request.Url.AbsolutePath
    if ($path -eq "/chat/send") {
        $name = [string]$ctx.Request.QueryString["name"]
        $text = [string]$ctx.Request.QueryString["text"]
        if ($text.Trim()) {
            $script:chatId++
            $clean = { param($v, $n) ($v -replace "[\t\r\n]", " ").Trim().Substring(0, [Math]::Min($n, ($v -replace "[\t\r\n]", " ").Trim().Length)) }
            $script:chat.Add([pscustomobject]@{ id = $script:chatId; time = (Get-Date -Format "HH:mm"); name = (& $clean $name 24); text = (& $clean $text 300) })
            while ($script:chat.Count -gt 200) { $script:chat.RemoveAt(0) }
        }
        Send-Text $ctx 200 "text/plain" "$script:chatId" $null
        continue
    }
    if ($path -eq "/chat/poll") {
        $since = 0; [void][int]::TryParse([string]$ctx.Request.QueryString["since"], [ref]$since)
        if ($since -gt $script:chatId) { $since = 0 }   # the gateway restarted
        $lines = ($script:chat | Where-Object { $_.id -gt $since } | ForEach-Object { "$($_.id)`t$($_.time)`t$($_.name)`t$($_.text)" }) -join "`n"
        Send-Text $ctx 200 "text/plain; charset=utf-8" $lines $null
        continue
    }
    if ($path -eq "/chat") {
        Send-Text $ctx 200 "text/html; charset=utf-8" $chatPage $null
        continue
    }
    if ($ctx.Request.Url.AbsolutePath -eq "/ai") {
        try {
            $answer = Ask-AI $ctx.Request.QueryString["q"] $ctx.Request.QueryString["ctx"]
            Send-Text $ctx 200 "text/plain; charset=utf-8" $answer $null
            Write-Host ("  AI answered ({0} chars)" -f $answer.Length)
        } catch {
            Send-Text $ctx 502 "text/plain" ("AI service unavailable: " + $_.Exception.Message) $null
            Write-Host "  AI failed: $($_.Exception.Message)" -ForegroundColor Red
        }
        continue
    }
    $url = $ctx.Request.QueryString["url"]
    if ($ctx.Request.Url.AbsolutePath -ne "/fetch" -or -not $url) {
        Send-Text $ctx 200 "text/plain" "Ferrum gateway OK" $null
        continue
    }
    try {
        $resp = Invoke-WebRequest -Uri $url -UseBasicParsing -UserAgent $agent -Headers @{ "Accept-Language" = "en-US,en;q=0.9" } -TimeoutSec 25 -MaximumRedirection 8
        $html = [string]$resp.Content
        $type = [string]$resp.Headers["Content-Type"]
        if (-not $type) { $type = "text/html" }
        $final = $url
        try { $final = $resp.BaseResponse.ResponseUri.AbsoluteUri } catch {}
        # Ferrum cannot run scripts or styles: strip them to save memory
        $html = [regex]::Replace($html, "(?is)<script\b.*?</script>", "")
        $html = [regex]::Replace($html, "(?is)<style\b.*?</style>", "")
        $html = [regex]::Replace($html, "(?is)<svg\b.*?</svg>", "")
        $html = [regex]::Replace($html, "(?is)<!--.*?-->", "")
        # reading view: keep the page's main content, drop menus and footers
        if ($type -like "*html*") {
            $title = [regex]::Match($html, "(?is)<title\b[^>]*>.*?</title>").Value
            $main = [regex]::Match($html, "(?is)<main\b.*</main>").Value
            if (-not $main) { $main = [regex]::Match($html, "(?is)<article\b.*</article>").Value }
            if ($main.Length -gt 2000) { $html = $title + $main }
            # Wikipedia: start at the article itself (skip the language menu and tools)
            $at = $html.IndexOf('id="mw-content-text"')
            if ($at -gt 0) {
                $h1 = [regex]::Match($html, "(?is)<h1\b.*?</h1>").Value
                $html = $title + $h1 + "<div " + $html.Substring($at)
            }
            foreach ($tag in "nav", "footer", "aside", "form", "noscript") {
                $html = [regex]::Replace($html, "(?is)<$tag\b.*?</$tag>", "")
            }
            # Wikipedia: no [edit] links, no table-of-contents toggles
            $html = [regex]::Replace($html, '(?is)<span class="mw-editsection">.*?</span>\s*</span>', "")
        }
        if ($html.Length -gt 1500000) { $html = $html.Substring(0, 1500000) }
        Send-Text $ctx 200 $type $html $final
        Write-Host ("  {0}  {1} KB" -f $url, [int]($html.Length / 1024))
    } catch {
        $msg = $_.Exception.Message
        $code = 502
        try { $code = [int]$_.Exception.Response.StatusCode } catch {}
        Send-Text $ctx $code "text/html" "<title>Gateway error</title><h1>Could not fetch the page</h1><p>$([Net.WebUtility]::HtmlEncode($msg))</p>" $url
        Write-Host "  $url  failed: $msg" -ForegroundColor Red
    }
}
} finally {
    Stop-RbBrowser
    Stop-Camera
}
