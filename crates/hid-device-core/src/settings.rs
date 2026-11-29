//! The settings the device keeps in its own flash, and how they are written down.
//!
//! The record is eight bytes: a tag, a version, one byte per setting, and a checksum. Flash that
//! was never written (all `0xFF`), a record from another version and a damaged one all read back
//! as "no record", and the device then starts from the defaults. Free of any HAL, so it is tested
//! on the host; the firmware only moves the bytes to and from the flash (`firmware/src/store.rs`).

/// Bytes in a stored record.
pub const RECORD_LEN: usize = 8;

const TAG: [u8; 3] = *b"HDS";
const VERSION: u8 = 1;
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

/// Everything the menu can change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub rotation: Rotation,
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
        out[RECORD_LEN - 1] = checksum(&out[..RECORD_LEN - 1]);
        out
    }

    /// The settings in a stored record, or `None` if it is not a valid one.
    pub fn decode(record: &[u8]) -> Option<Self> {
        let record: &[u8; RECORD_LEN] = record.get(..RECORD_LEN)?.try_into().ok()?;
        if record[..3] != TAG
            || record[3] != VERSION
            || record[RECORD_LEN - 1] != checksum(&record[..RECORD_LEN - 1])
        {
            return None;
        }
        let rotation = match record[4] {
            0 => Rotation::Normal,
            1 => Rotation::Flipped,
            _ => return None,
        };
        Some(Self { rotation })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_as_written() {
        for rotation in [Rotation::Normal, Rotation::Flipped] {
            let settings = Settings { rotation };
            assert_eq!(Settings::decode(&settings.encode()), Some(settings));
        }
    }

    #[test]
    fn the_two_rotations_are_different_records() {
        let a = Settings::default().encode();
        let b = Settings {
            rotation: Rotation::Flipped,
        }
        .encode();
        assert_ne!(a, b);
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
