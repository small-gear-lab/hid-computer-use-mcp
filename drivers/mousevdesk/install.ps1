# Signs mousevdesk with a self-made test certificate and installs it. Needs an elevated PowerShell
# and Windows in test-signing mode (bcdedit /set testsigning on, then a restart).
#
#   pwsh -NoProfile -File install.ps1          # sign and install
#   pwsh -NoProfile -File install.ps1 -Remove  # uninstall the driver (the certificate stays)
#
# Build first with build.ps1; this script uses .\out\mousevdesk.sys.
param([switch]$Remove)
$ErrorActionPreference = 'Stop'

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrator')) {
    throw 'Run this from an elevated (administrator) PowerShell.'
}

if ($Remove) {
    $published = pnputil /enum-drivers | Out-String
    $blocks = $published -split "(\r?\n){2,}" | Where-Object { $_ -match 'mousevdesk' }
    foreach ($b in $blocks) {
        if ($b -match '(oem\d+\.inf)') { pnputil /delete-driver $Matches[1] /uninstall /force }
    }
    return
}

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$out = Join-Path $here 'out'
$pkg = Join-Path $out 'package'
if (-not (Test-Path "$out\mousevdesk.sys")) { throw 'Build first: pwsh -NoProfile -File build.ps1' }

$kits = 'C:\Program Files (x86)\Windows Kits\10'
$ver = (Get-ChildItem "$kits\bin" -Directory | Where-Object { $_.Name -match '^10\.' -and (Test-Path "$($_.FullName)\x64\signtool.exe") } |
        Sort-Object Name | Select-Object -Last 1).Name
$signtool = "$kits\bin\$ver\x64\signtool.exe"
$inf2cat = "$kits\bin\$ver\x86\Inf2Cat.exe"

# The test certificate: made once, trusted as a root and as a publisher on this machine only.
$subject = 'CN=HID Computer Use test driver'
$cert = Get-ChildItem Cert:\LocalMachine\My | Where-Object Subject -eq $subject | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject -CertStoreLocation Cert:\LocalMachine\My `
        -NotAfter (Get-Date).AddYears(5)
    $file = Join-Path $out 'test-driver.cer'
    Export-Certificate -Cert $cert -FilePath $file | Out-Null
    Import-Certificate -FilePath $file -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $file -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
}

Remove-Item -Recurse -Force $pkg -ErrorAction SilentlyContinue
New-Item -ItemType Directory $pkg | Out-Null
Copy-Item "$out\mousevdesk.sys", "$here\mousevdesk.inf" $pkg

& $inf2cat "/driver:$pkg" '/os:10_x64'
if ($LASTEXITCODE) { throw 'Inf2Cat failed' }
foreach ($f in 'mousevdesk.sys', 'mousevdesk.cat') {
    & $signtool sign /v /fd SHA256 /sha1 $cert.Thumbprint "$pkg\$f"
    if ($LASTEXITCODE) { throw "signing $f failed" }
}

pnputil /add-driver "$pkg\mousevdesk.inf" /install
