# A throw-away window for the real-device tests (crates/mcp-server/tests/real_window.rs): a text box
# that takes the keyboard focus. It prints one JSON line when it is up, and, after 25 seconds, one
# with what the text box holds, then closes.
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object System.Windows.Forms.Form
$f.Text = 'hid-test-window'; $f.TopMost = $true; $f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(300, 300); $f.Size = New-Object System.Drawing.Size(520, 200)
$tb = New-Object System.Windows.Forms.TextBox; $tb.Location = '20,20'; $tb.Size = '460,30'; $f.Controls.Add($tb)
$f.Show(); $f.Activate(); [void]$tb.Focus()
[Console]::WriteLine('{"ready":true}')
$end = (Get-Date).AddSeconds(25)
while ((Get-Date) -lt $end) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 20 }
[Console]::WriteLine((@{text = $tb.Text} | ConvertTo-Json -Compress))
$f.Close()
