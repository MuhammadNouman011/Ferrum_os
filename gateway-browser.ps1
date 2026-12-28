# Ferrum Browser "full web" renderer, loaded by gateway.ps1
#
# Ferrum's own HTML engine shows text and links only. For full pages (pictures,
# styles, JavaScript) the gateway runs Microsoft Edge or Google Chrome headless
# on this PC, with its own empty profile. The work is done in gateway-browser.cs,
# which Windows PowerShell compiles in memory when the gateway starts.

$rbProfile = Join-Path $env:TEMP "ferrum-browser-profile"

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
    # ends a renderer left behind by an earlier gateway run
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe' OR Name='chrome.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*ferrum-browser-profile*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

# Takes over the listener: page requests are answered in the background, all others
# come out of [FerrumWeb]::Next().
function Start-RbBrowser($listener) {
    Stop-RbBrowser
    Add-Type -Path (Join-Path $PSScriptRoot "gateway-browser.cs") -ReferencedAssemblies System, System.Core, System.Web.Extensions
    [FerrumWeb]::Start($listener, (Find-RbExe), $rbProfile)
}
