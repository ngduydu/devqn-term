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

# The control refuses to connect to its own computer by the usual names, so the real name points to 127.0.0.2.
# With the certificate trusted there is no question to answer.
Add-Content "$env:windir\System32\drivers\etc\hosts" "`r`n127.0.0.2 $env:COMPUTERNAME"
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

$failed = @()
foreach ($engine in 'windows', 'rust') {
  # Portable mode: the app uses the "data" folder next to it
  $home2 = Join-Path $env:RUNNER_TEMP "app-$engine"
  New-Item -ItemType Directory -Force "$home2\data" | Out-Null
  Copy-Item $Exe "$home2\devqn-term.exe"
  Get-ChildItem (Split-Path $Exe) -Filter WebView2Loader.dll | Copy-Item -Destination $home2
  $session = @{ Id = 'w'; Kind = 'Rdp'; Name = 'test'; Host = $env:COMPUTERNAME; Port = 3389; User = "$env:COMPUTERNAME\$user"
    Opt = @{ engine = $(if ($engine -eq 'rust') { 'rust' } else { '' }) } }
  @{ Version = 1; Sessions = @($session) } | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 "$home2\data\sessions.json"
  '{"language":"en","restoreTabs":true,"openTabs":["w"]}' | Set-Content -Encoding ascii "$home2\data\settings.json"
  cmdkey "/generic:w.DevQN Term" /user:w "/pass:$pass" | Out-Null

  $app = Start-Process "$home2\devqn-term.exe" -PassThru
  $log = "$home2\data\logs\rdp.log"
  $want = $(if ($engine -eq 'rust') { 'built-in engine: shows Picture' } else { 'native: shows Picture' })
  $ok = $false
  for ($i = 0; $i -lt 90 -and -not $ok; $i++) {
    Start-Sleep 1
    $ok = (Test-Path $log) -and (Select-String -Quiet -SimpleMatch $want $log)
    if ($i -in 10, 30, 60) { Save-Screen "$engine-$i" }
  }
  Start-Sleep 5
  Save-Screen "$engine-end"
  if (Test-Path $log) { Copy-Item $log "$Out\$engine.log"; Get-Content $log }
  Write-Host "$engine engine: $(if ($ok) { 'picture' } else { 'NO PICTURE' })"
  if (-not $ok) { $failed += $engine }
  Stop-Process $app -Force
  Start-Sleep 5
}
if ($failed) { throw "No picture with: $($failed -join ', ')" }
