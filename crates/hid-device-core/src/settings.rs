//! The settings the device keeps in its own flash, and how they are written down.
//!
//! The record is eight bytes: a tag, a version, one byte per setting, and a checksum. Flash that
//! was never written (all `0xFF`), a record from an unknown version and a damaged one all read back
//! as "no record", and the device then starts from the defaults. Version 1 (the screen rotation
//! only) is still read, with the brightness at its default, so an upgrade keeps the rotation. Free of any HAL, so it is tested
//! on the host; the firmware only moves the bytes to and from the flash (`firmware/src/store.rs`).

/// Bytes in a stored record.
pub const RECORD_LEN: usize = 8;

const TAG: [u8; 3] = *b"HDS";
/// The version written now: rotation and brightness.
const VERSION: u8 = 2;
/// The first version: the rotation only.
const VERSION_ROTATION_ONLY: u8 = 1;
/// Mixed into the checksum so a record of zeros is not a valid one.
const CHECK_SEED: u8 = 0x5A;

/// How the picture on the screen is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    /// The way the screen has always been drawn.
    #[default]
    Normal,
    /// Turned half a turn (180 degrees).
    Flipped,
}

/// The backlight levels the menu steps through, in percent of full brightness. Four steps, because
/// that is what is told apart on a screen at a glance; the last is full brightness.
pub const BRIGHTNESS_LEVELS: [u8; 4] = [25, 50, 75, 100];

/// Full brightness: how the screen was lit before there was a setting.
pub const DEFAULT_BRIGHTNESS: u8 = 100;

/// Everything the menu can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub rotation: Rotation,
    /// Backlight in percent: one of [`BRIGHTNESS_LEVELS`].
    pub brightness: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rotation: Rotation::default(),
            brightness: DEFAULT_BRIGHTNESS,
        }
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(CHECK_SEED, |acc, b| acc ^ b)
}

impl Settings {
    /// The record to store.
    pub fn encode(&self) -> [u8; RECORD_LEN] {
        let mut out = [0u8; RECORD_LEN];
        out[..3].copy_from_slice(&TAG);
        out[3] = VERSION;
        out[4] = match self.rotation {
            Rotation::Normal => 0,
            Rotation::Flipped => 1,
        };
        out[5] = self.brightness;
        out[RECORD_LEN - 1] = checksum(&out[..RECORD_LEN - 1]);
        out
    }

    /// The settings in a stored record, or `None` if it is not a valid one.
    pub fn decode(record: &[u8]) -> Option<Self> {
        let record: &[u8; RECORD_LEN] = record.get(..RECORD_LEN)?.try_into().ok()?;
        if record[..3] != TAG || record[RECORD_LEN - 1] != checksum(&record[..RECORD_LEN - 1]) {
            return None;
        }
        let brightness = match record[3] {
            VERSION if BRIGHTNESS_LEVELS.contains(&record[5]) => record[5],
            VERSION_ROTATION_ONLY => DEFAULT_BRIGHTNESS,
            _ => return None,
        };
        let rotation = match record[4] {
            0 => Rotation::Normal,
            1 => Rotation::Flipped,
            _ => return None,
        };
        Some(Self {
            rotation,
            brightness,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_as_written() {
        for rotation in [Rotation::Normal, Rotation::Flipped] {
            for brightness in BRIGHTNESS_LEVELS {
                let settings = Settings {
                    rotation,
                    brightness,
                };
                assert_eq!(Settings::decode(&settings.encode()), Some(settings));
            }
        }
    }

    #[test]
    fn the_defaults_are_the_way_the_screen_always_was() {
        let settings = Settings::default();
        assert_eq!(settings.rotation, Rotation::Normal);
        assert_eq!(settings.brightness, 100);
        assert_eq!(*BRIGHTNESS_LEVELS.last().unwrap(), DEFAULT_BRIGHTNESS);
    }

    /// What the firmware that only knew the rotation wrote: version 1, the rotation byte, zeros.
    fn version_one_record(rotation: u8) -> [u8; RECORD_LEN] {
        let mut record = [0u8; RECORD_LEN];
        record[..3].copy_from_slice(&TAG);
        record[3] = VERSION_ROTATION_ONLY;
        record[4] = rotation;
        record[RECORD_LEN - 1] = checksum(&record[..RECORD_LEN - 1]);
        record
    }

    #[test]
    fn an_old_rotation_only_record_keeps_its_rotation_and_gets_the_default_brightness() {
        assert_eq!(
            Settings::decode(&version_one_record(1)),
            Some(Settings {
                rotation: Rotation::Flipped,
                brightness: DEFAULT_BRIGHTNESS
            })
        );
        assert_eq!(
            Settings::decode(&version_one_record(0)),
            Some(Settings::default())
        );
        // the one that was really written by the firmware before the brightness existed
        assert_eq!(
            Settings::decode(&[
                b'H',
                b'D',
                b'S',
                1,
                1,
                0,
                0,
                0x5A ^ b'H' ^ b'D' ^ b'S' ^ 1 ^ 1
            ]),
            Some(Settings {
                rotation: Rotation::Flipped,
                brightness: 100
            })
        );
    }

    #[test]
    fn a_brightness_that_is_not_a_level_is_no_record() {
        for odd in [0u8, 1, 60, 101, 255] {
            let mut record = Settings::default().encode();
            record[5] = odd;
            record[RECORD_LEN - 1] = checksum(&record[..RECORD_LEN - 1]);
            assert_eq!(Settings::decode(&record), None, "{odd}");
        }
    }

    #[test]
    fn the_two_rotations_are_different_records() {
        let a = Settings::default().encode();
        let b = Settings {
            rotation: Rotation::Flipped,
            ..Settings::default()
        }
        .encode();
        let c = Settings {
            brightness: 50,
            ..Settings::default()
        }
        .encode();
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(b, c);
    }

    #[test]
    fn flash_that_was_never_written_is_no_record() {
        assert_eq!(Settings::decode(&[0xFF; RECORD_LEN]), None);
        assert_eq!(Settings::decode(&[0x00; RECORD_LEN]), None);
        assert_eq!(Settings::decode(&[]), None);
        assert_eq!(Settings::decode(&[0xFF; 4]), None);
    }

    #[test]
    fn a_damaged_or_foreign_record_is_no_record() {
        let good = Settings {
            rotation: Rotation::Flipped,
            brightness: 50,
        }
        .encode();
        // any single changed byte is noticed
        for i in 0..RECORD_LEN {
            let mut bad = good;
            bad[i] ^= 0x01;
            assert_eq!(Settings::decode(&bad), None, "byte {i}");
        }
        // another version, even with a matching checksum
        let mut other = good;
        other[3] = VERSION + 1;
        other[RECORD_LEN - 1] = checksum(&other[..RECORD_LEN - 1]);
        assert_eq!(Settings::decode(&other), None);
        // a rotation this firmware does not know, even with a matching checksum
        let mut odd = good;
        odd[4] = 7;
        odd[RECORD_LEN - 1] = checksum(&odd[..RECORD_LEN - 1]);
        assert_eq!(Settings::decode(&odd), None);
    }

    #[test]
    fn a_longer_buffer_is_fine() {
        let mut buffer = [0xFFu8; 64];
        buffer[..RECORD_LEN].copy_from_slice(&Settings::default().encode());
        assert_eq!(Settings::decode(&buffer), Some(Settings::default()));
    }
}
