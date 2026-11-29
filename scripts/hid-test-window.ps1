# A throw-away window for the real-device tests (crates/mcp-server/tests/real_window.rs): a text box
# that takes the keyboard focus, a button, and a pad that counts right clicks, double clicks, a drag and
# the mouse wheel, and records the key codes the text box receives. It prints one JSON line when it is up (with the positions of the button and the
# pad's centre), and, after 25 seconds, one with what it counted, then closes.
#
#   -X, -Y   where the window's top-left corner goes, in physical pixels of the desktop (default 300,300)
param([int]$X = 300, [int]$Y = 300)

# Per-monitor DPI aware, so that every position here is in physical pixels, the same as the ones the
# tests work with, whatever the scaling of the monitor the window is on.
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public class Dpi { [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v); }'
[void][Dpi]::SetProcessDpiAwarenessContext([IntPtr](-4))

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName Microsoft.VisualBasic
$f = New-Object System.Windows.Forms.Form
$f.Text = 'hid-test-window'; $f.TopMost = $true; $f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point($X, $Y); $f.Size = New-Object System.Drawing.Size(560, 320)
$tb = New-Object System.Windows.Forms.TextBox; $tb.Location = '20,20'; $tb.Size = '500,30'; $f.Controls.Add($tb)
$script:clicks = 0; $script:right = 0; $script:doubles = 0; $script:dragdx = 0; $script:wheel = 0
$script:downx = 0
$script:keys = New-Object System.Collections.ArrayList
$tb.Add_KeyDown({ param($s, $e) [void]$script:keys.Add([int]$e.KeyValue) })
$btn = New-Object System.Windows.Forms.Button; $btn.Text = 'click'; $btn.Location = '20,70'; $btn.Size = '120,40'
$btn.Add_Click({ $script:clicks++ }); $f.Controls.Add($btn)

$pad = New-Object System.Windows.Forms.Panel; $pad.Location = '160,70'; $pad.Size = '360,160'
$pad.BackColor = [System.Drawing.Color]::LightGray
$pad.Add_MouseDown({ param($s, $e) if ($e.Button -eq 'Left') { $script:downx = $e.X } })
$pad.Add_MouseUp({ param($s, $e)
    if ($e.Button -eq 'Right') { $script:right++ }
    if ($e.Button -eq 'Left' -and [Math]::Abs($e.X - $script:downx) -gt 50) { $script:dragdx = $e.X - $script:downx } })
$pad.Add_DoubleClick({ $script:doubles++ })
$f.Controls.Add($pad)
# The wheel goes to the control that has the focus; count it wherever it lands.
foreach ($c in @($f, $tb, $btn, $pad)) { $c.Add_MouseWheel({ param($s, $e) $script:wheel += $e.Delta }) }

$f.Show(); $f.Activate(); [Microsoft.VisualBasic.Interaction]::AppActivate('hid-test-window'); [void]$tb.Focus()
$b = $btn.PointToScreen((New-Object System.Drawing.Point(60, 20)))
$p = $pad.PointToScreen((New-Object System.Drawing.Point(180, 80)))
[Console]::WriteLine((@{ready = $true; bx = [int]$b.X; by = [int]$b.Y; px = [int]$p.X; py = [int]$p.Y} | ConvertTo-Json -Compress))
$end = (Get-Date).AddSeconds(25)
while ((Get-Date) -lt $end) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
[Console]::WriteLine((@{text = $tb.Text; clicks = $script:clicks; right = $script:right; doubles = $script:doubles; dragdx = $script:dragdx; wheel = $script:wheel; keys = @($script:keys)} | ConvertTo-Json -Compress))
$f.Close()
