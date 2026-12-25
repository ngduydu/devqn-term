# Opens a real Remote Desktop session from the built app to this same computer and checks that a picture appears.
# For throwaway machines only (GitHub Actions): it turns on Remote Desktop, adds an administrator and trusts a certificate.
param([Parameter(Mandatory)][string]$Exe, [string]$Out = 'rdp-test')
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This script changes the computer. It only runs in CI.' }
New-Item -ItemType Directory -Force $Out | Out-Null

$user = 'rdptest'
$pass = 'T' + [guid]::NewGuid().ToString('N').Substring(0, 18) + '9z'
net user $user $pass /add | Out-Null
net localgroup Administrators $user /add | Out-Null
Set-ItemProperty 'HKLM:\System\CurrentControlSet\Control\Terminal Server' fDenyTSConnections 0
Enable-NetFirewallRule -DisplayGroup 'Remote Desktop'
Start-Service TermService
for ($i = 0; $i -lt 30 -and -not (Test-NetConnection 127.0.0.1 -Port 3389 -InformationLevel Quiet); $i++) { Start-Sleep 1 }

# With the certificate trusted there is no question to answer.
$cert = Get-ChildItem 'Cert:\LocalMachine\Remote Desktop' | Select-Object -First 1
if ($cert) {
  $root = New-Object System.Security.Cryptography.X509Certificates.X509Store 'Root', 'LocalMachine'
  $root.Open('ReadWrite'); $root.Add($cert); $root.Close()
}

function Save-Screen($name) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $img = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($img).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $img.Save((Join-Path (Resolve-Path $Out) "$name.png"))
}

# Portable mode: the app uses the "data" folder next to it
$home2 = Join-Path $env:RUNNER_TEMP 'app'
New-Item -ItemType Directory -Force "$home2\data" | Out-Null
Copy-Item $Exe "$home2\devqn-term.exe"
Get-ChildItem (Split-Path $Exe) -Filter WebView2Loader.dll | Copy-Item -Destination $home2
$session = @{ Id = 'w'; Kind = 'Rdp'; Name = 'test'; Host = $env:COMPUTERNAME; Port = 3389; User = "$env:COMPUTERNAME\$user"; Opt = @{} }
@{ Version = 1; Sessions = @($session) } | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 "$home2\data\sessions.json"
'{"language":"en","restoreTabs":true,"openTabs":["w"]}' | Set-Content -Encoding ascii "$home2\data\settings.json"
cmdkey "/generic:w.DevQN Term" /user:w "/pass:$pass" | Out-Null

$app = Start-Process "$home2\devqn-term.exe" -PassThru
$log = "$home2\data\logs\rdp-$(Get-Date -Format yyyy-MM-dd).log"
$ok = $false
for ($i = 0; $i -lt 90 -and -not $ok; $i++) {
  Start-Sleep 1
  $ok = (Test-Path $log) -and (Select-String -Quiet 'rdp: picture' $log)
}
Start-Sleep 25
Save-Screen 'end'
if (Test-Path $log) { Copy-Item $log "$Out\rdp.log"; Get-Content $log }
Stop-Process $app -Force
if (-not $ok) { throw 'No picture' }
