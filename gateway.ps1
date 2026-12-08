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

while ($listener.IsListening) {
    $ctx = $listener.GetContext()
    $url = $ctx.Request.QueryString["url"]
    if ($ctx.Request.Url.AbsolutePath -ne "/fetch" -or -not $url) {
        Send-Text $ctx 200 "text/plain" "Ferrum gateway OK" $null
        continue
    }
    try {
        $resp = Invoke-WebRequest -Uri $url -UseBasicParsing -UserAgent $agent -TimeoutSec 20 -MaximumRedirection 8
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
