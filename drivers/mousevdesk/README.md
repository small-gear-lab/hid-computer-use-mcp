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

After installing, unplug and plug the device again. If something goes wrong (the mouse stack
misbehaves), unplug the device: the filter is attached to its device node only, so the machine's
other mice and the keyboard are unaffected.

After `-Remove`, plug the device in again and check that the filter is gone from its device node
(`Get-PnpDeviceProperty -InstanceId <id> -KeyName DEVPKEY_Device_UpperFilters`); run `-Remove` while
the device is plugged in.

## Verify

With the driver installed, an absolute move to the far right of the device's range should land on
the right edge of the virtual desktop (the secondary monitor), not on the primary's right edge. See
#27 for the measurements this is compared against.
