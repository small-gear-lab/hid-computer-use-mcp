//! Keeps the settings (`hid_device_core::settings`) in the device's flash, so they survive being
//! unplugged.
//!
//! The record lives in the first sector of the partition table's `nvs` data partition (the one
//! `espflash` puts at 0x9000 by default). This firmware does not use NVS for anything else, and
//! flashing a new firmware leaves that partition alone, so the settings outlive an update too.
//! Everything here fails soft: a flash that cannot be read gives the defaults, and a write that
//! fails only costs the saving (the settings still apply until the next power-up).
//!
//! A sector erase takes some tens of milliseconds, during which the chip cannot run code from
//! flash. The caller saves only while the menu is open and the device is stopped, so a late USB
//! packet at that moment costs nothing.

use esp_bootloader_esp_idf::partitions::{
    DataPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionEntry, PartitionType,
    read_partition_table,
};
use esp_hal::peripherals::FLASH;
use esp_storage::FlashStorage;
use hid_device_core::settings::{RECORD_LEN, Settings};

pub struct Store {
    flash: FlashStorage<'static>,
}

impl Store {
    pub fn new(flash: FLASH<'static>) -> Self {
        Self {
            flash: FlashStorage::new(flash),
        }
    }

    /// The `nvs` partition, if the table has one.
    fn partition(&mut self) -> Option<PartitionEntry> {
        let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
        let table = read_partition_table(&mut self.flash, &mut table).ok()?;
        table
            .find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
            .ok()?
    }

    /// The stored settings, or the defaults if there are none (or they cannot be read).
    pub fn load(&mut self) -> Settings {
        let Some(entry) = self.partition() else {
            return Settings::default();
        };
        let mut region = entry.as_flash_region(&mut self.flash);
        let mut record = [0u8; RECORD_LEN];
        if region.read(0, &mut record).is_err() {
            return Settings::default();
        }
        Settings::decode(&record).unwrap_or_default()
    }

    /// Writes the settings. `false` if the flash would not take them.
    pub fn save(&mut self, settings: &Settings) -> bool {
        let Some(entry) = self.partition() else {
            return false;
        };
        let mut region = entry.as_flash_region(&mut self.flash);
        region.erase(0, FlashStorage::SECTOR_SIZE).is_ok()
            && region.write(0, &settings.encode()).is_ok()
    }
}
