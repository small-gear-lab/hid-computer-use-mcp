# mousevdesk

A small Windows kernel driver (KMDF upper filter) for the absolute mouse of the USB HID device.

## Why

An absolute HID mouse reports 0..32767 on each axis, and Windows maps that range onto the **primary
monitor** only. With a second monitor the pointer could not be sent there (measured in #27). Windows
maps the range onto the whole **virtual desktop** when the mouse input record carries
`MOUSE_VIRTUAL_DESKTOP`, and a HID device cannot ask for that. This filter sets the flag on absolute
moves, so the host side can address every monitor by computing a position in virtual-desktop space
(`HidSpace::VirtualDesktop`).

It is installed on one device node only (`HID\VID_1209&PID_0001&MI_03&COL01`, the absolute mouse).
Other mice are not touched. The relative mouse (COL02) is not touched either, and it would not be
changed anyway: the filter only looks at records with `MOUSE_MOVE_ABSOLUTE`.

## Build

Needs Visual Studio (C++ tools) and the Windows Driver Kit. No MSBuild kernel-mode toolset is
needed; `build.ps1` calls `cl` and `link` directly.

```powershell
pwsh -NoProfile -File build.ps1
```

PowerShell will not run a script from a network path (such as `\\wsl.localhost\...`); copy this
directory to a local one first.

## Install (test signing)

The driver is signed with a self-made certificate, so Windows must be in test-signing mode
(`bcdedit /set testsigning on` from an elevated prompt, then restart). The certificate is trusted on
this machine only.

```powershell
# elevated PowerShell
pwsh -NoProfile -File install.ps1            # sign and install
pwsh -NoProfile -File install.ps1 -Remove    # uninstall
```

Test-signing mode cannot be turned on while Secure Boot is on; turn Secure Boot off in the firmware
setup first. `install.ps1 -RemoveCert` deletes the test certificate again; `-Remove` leaves it.
The INF matches Windows 11 and later only (the driver asks for KMDF 1.33).

After installing, unplug and plug the device again. The INF matches the device by its hardware ID
(VID and PID), not by its serial number, so flashing a firmware that changes the serial number keeps
the filter (checked: after the serial became the chip's MAC the filter was bound again by itself, the
service was `Running`, and the node's name still ends in `(virtual desktop)`). If something goes wrong (the mouse stack
misbehaves), unplug the device: the filter is attached to its device node only, so the machine's
other mice and the keyboard are unaffected.

After `-Remove`, plug the device in again and check that the filter is gone from its device node
(`Get-PnpDeviceProperty -InstanceId <id> -KeyName DEVPKEY_Device_UpperFilters`); run `-Remove` while
the device is plugged in.

**With the filter installed, set `hid_space = "virtual_desktop"` in the profile.** The device's range
no longer is the primary monitor's, so a profile that still says `primary` puts clicks in the wrong
place (a test that clicked a button with `primary` missed it).

## Verify

With the driver installed and `hid_space = "virtual_desktop"`, a position on any monitor is reached
exactly, and the pointer can go back and forth between monitors. The ignored test
`crates/mcp-server/tests/real_virtual_desktop.rs` checks it on a real device (centre and corners of
every monitor, alternating between them; moves only):

```powershell
$env:HID_SERIAL_PORT='COM5'; $env:INPUT_EXE='...\input.exe'; $env:CAPTURE_EXE='...\capture.exe'
cargo test -p computer-use-mcp --test real_virtual_desktop -- --ignored --nocapture
```

Measured on a primary 1920x1080 plus a secondary of 3840x2160 at 125% scaling: every point was off
by 0 px. No scale factor is needed in the conversion: the monitor rectangles that `capture --list`
reports have physical sizes, and the virtual desktop made of them is the range Windows spreads the
device's 0..32767 over. Only a program that reads the pointer with a DPI-unaware API sees positions
squeezed by the scaling, which is not a problem of the driver.
