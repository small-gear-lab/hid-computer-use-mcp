# A throw-away window for the real-device tests (crates/mcp-server/tests/real_window.rs): a text box
# that takes the keyboard focus and a button. It prints one JSON line when it is up (with the position
# of the button), and, after 25 seconds, one with what the text box holds and how often the button was
# clicked, then closes.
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
$f.Location = New-Object System.Drawing.Point($X, $Y); $f.Size = New-Object System.Drawing.Size(520, 200)
$tb = New-Object System.Windows.Forms.TextBox; $tb.Location = '20,20'; $tb.Size = '460,30'; $f.Controls.Add($tb)
$script:clicks = 0
$btn = New-Object System.Windows.Forms.Button; $btn.Text = 'click'; $btn.Location = '20,70'; $btn.Size = '120,40'
$btn.Add_Click({ $script:clicks++ }); $f.Controls.Add($btn)
$f.Show(); $f.Activate(); [Microsoft.VisualBasic.Interaction]::AppActivate('hid-test-window'); [void]$tb.Focus()
$c = $btn.PointToScreen((New-Object System.Drawing.Point(60, 20)))
[Console]::WriteLine((@{ready = $true; bx = [int]$c.X; by = [int]$c.Y} | ConvertTo-Json -Compress))
$end = (Get-Date).AddSeconds(25)
while ((Get-Date) -lt $end) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
[Console]::WriteLine((@{text = $tb.Text; clicks = $script:clicks} | ConvertTo-Json -Compress))
$f.Close()
