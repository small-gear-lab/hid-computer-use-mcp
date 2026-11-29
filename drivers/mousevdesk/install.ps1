# Signs mousevdesk with a self-made test certificate and installs it. Needs an elevated PowerShell
# and Windows in test-signing mode (bcdedit /set testsigning on, then a restart; Secure Boot has to be
# off for that).
#
#   pwsh -NoProfile -File install.ps1               # sign and install
#   pwsh -NoProfile -File install.ps1 -Remove       # uninstall the driver (the certificate stays)
#   pwsh -NoProfile -File install.ps1 -RemoveCert   # delete the test certificate from this machine
#
# Build first with build.ps1; this script uses .\out\mousevdesk.sys.
param([switch]$Remove, [switch]$RemoveCert)
$ErrorActionPreference = 'Stop'
$subject = 'CN=HID Computer Use test driver'

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this from an elevated (administrator) PowerShell.'
}

# pnputil: 0 is success and 3010 is success with a restart wanted; anything else is a failure.
function Invoke-Pnputil {
    & pnputil @args
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3010) { throw "pnputil $($args -join ' ') failed ($LASTEXITCODE)" }
    if ($LASTEXITCODE -eq 3010) { Write-Host 'A restart is needed to finish.' }
}

if ($RemoveCert) {
    foreach ($store in 'My', 'Root', 'TrustedPublisher') {
        Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -eq $subject | Remove-Item
    }
    return
}

if ($Remove) {
    # Only a package whose original name is exactly mousevdesk.inf, and only when there is exactly one.
    $text = (pnputil /enum-drivers | Out-String)
    $found = @()
    $published = $null
    foreach ($line in $text -split "\r?\n") {
        if ($line -match '^\s*[^:]+:\s+(oem\d+\.inf)\s*$') { $published = $Matches[1] }
        elseif ($line -match '^\s*[^:]+:\s+mousevdesk\.inf\s*$' -and $published) { $found += $published }
    }
    if ($found.Count -ne 1) { throw "Expected exactly one installed mousevdesk package, found $($found.Count). Nothing was removed." }
    Invoke-Pnputil '/delete-driver' $found[0] '/uninstall'
    return
}

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $here 'out'
$pkg = Join-Path $out 'package'
if (-not (Test-Path "$out\mousevdesk.sys")) { throw 'Build first: pwsh -NoProfile -File build.ps1' }

$kits = 'C:\Program Files (x86)\Windows Kits\10'
$ver = (Get-ChildItem "$kits\bin" -Directory | Where-Object {
        $_.Name -match '^10\.' -and (Test-Path "$($_.FullName)\x64\signtool.exe") -and (Test-Path "$($_.FullName)\x86\Inf2Cat.exe") } |
    Sort-Object Name | Select-Object -Last 1).Name
if (-not $ver) { throw 'signtool.exe and Inf2Cat.exe were not found in the Windows Kits.' }
$signtool = "$kits\bin\$ver\x64\signtool.exe"
$inf2cat = "$kits\bin\$ver\x86\Inf2Cat.exe"

# The test certificate: made once, then trusted as a root and as a publisher on this machine only.
# Each store is checked on its own, so a run that stopped half way is repaired by the next one.
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date) } |
    Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\LocalMachine\My `
        -NotAfter (Get-Date).AddYears(5)
}
$file = Join-Path $out 'test-driver.cer'
Export-Certificate -Cert $cert -FilePath $file | Out-Null
foreach ($store in 'Root', 'TrustedPublisher') {
    if (-not (Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Thumbprint -eq $cert.Thumbprint)) {
        Import-Certificate -FilePath $file -CertStoreLocation "Cert:\LocalMachine\$store" | Out-Null
    }
}

Remove-Item -Recurse -Force $pkg -ErrorAction SilentlyContinue
New-Item -ItemType Directory $pkg | Out-Null
Copy-Item "$out\mousevdesk.sys", "$here\mousevdesk.inf" $pkg

& $inf2cat "/driver:$pkg" '/os:10_x64'
if ($LASTEXITCODE) { throw 'Inf2Cat failed' }
foreach ($f in 'mousevdesk.sys', 'mousevdesk.cat') {
    # /sm: the certificate is in the machine store, not the current user's.
    & $signtool sign /v /sm /s My /fd SHA256 /sha1 $cert.Thumbprint "$pkg\$f"
    if ($LASTEXITCODE) { throw "signing $f failed" }
}

Invoke-Pnputil '/add-driver' "$pkg\mousevdesk.inf" '/install'
