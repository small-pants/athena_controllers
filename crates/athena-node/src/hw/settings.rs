//! Settings in flash: sequential-storage on the partition labelled
//! `settings` in the node's partition table (see nodes/demo/partitions.csv).
//!
//! Each setting is range-checked on load; a bad value falls back to its
//! default and raises `SETTINGS_INVALID`. A missing partition or a flash
//! error raises `SETTINGS_STORAGE` and the node runs on defaults. Writes are
//! rate-limited (`crate::settings::MIN_WRITE_INTERVAL_MS`) to spare the
//! flash: call [`SettingsStore::flush`] periodically.

use core::ops::Range;

use embassy_embedded_hal::adapter::BlockingAsync;
use esp_bootloader_esp_idf::partitions::{PARTITION_TABLE_MAX_LEN, read_partition_table};
use esp_hal::peripherals::FLASH;
use esp_storage::FlashStorage;
use sequential_storage::cache::{Cache, Uncached};
use sequential_storage::map::{MapConfig, MapStorage};

use super::{faults, now_ms};
use crate::faults::FaultCode;
use crate::settings::{SetError, SettingDef, Settings, validate};

/// The partition label settings live in.
pub const PARTITION_LABEL: &str = "settings";

type Flash = BlockingAsync<FlashStorage<'static>>;
type Map = MapStorage<u8, Flash, Cache<Uncached, Uncached, Uncached, u8>>;

/// Key (1 byte) + i32 + item header, rounded up to the flash word.
const ITEM_BUF: usize = 32;

pub struct SettingsStore<const N: usize> {
    map: Option<Map>,
    settings: Settings<N>,
}

fn find_partition(flash: &mut FlashStorage<'static>) -> Option<Range<u32>> {
    let mut buf = [0u8; PARTITION_TABLE_MAX_LEN];
    let table = match read_partition_table(flash, &mut buf) {
        Ok(t) => t,
        Err(e) => {
            defmt::error!("settings: can't read the partition table: {}", e);
            return None;
        }
    };
    let part = table.iter().find(|p| p.label_as_str() == PARTITION_LABEL)?;
    Some(part.offset()..part.offset() + part.len())
}

impl<const N: usize> SettingsStore<N> {
    /// Open the settings partition and load every setting in `defs`.
    pub async fn open(flash: FLASH<'static>, defs: &'static [SettingDef]) -> Self {
        let mut settings = Settings::new(defs);
        let mut storage = FlashStorage::new(flash);
        let Some(range) = find_partition(&mut storage) else {
            defmt::error!(
                "settings: no \"{}\" partition; using defaults",
                PARTITION_LABEL
            );
            faults::raise(FaultCode::SETTINGS_STORAGE);
            return Self {
                map: None,
                settings,
            };
        };
        let config = match MapConfig::try_new(range) {
            Ok(c) => c,
            Err(_) => {
                defmt::error!("settings: partition isn't sector-aligned; using defaults");
                faults::raise(FaultCode::SETTINGS_STORAGE);
                return Self {
                    map: None,
                    settings,
                };
            }
        };
        let mut map: Map =
            MapStorage::new(BlockingAsync::new(storage), config, Cache::new_uncached());
        let mut buf = [0u8; ITEM_BUF];
        for def in defs.iter().take(N) {
            let stored = match map.fetch_item::<i32>(&mut buf, &def.key).await {
                Ok(v) => v,
                Err(e) => {
                    defmt::error!("settings: reading {} failed: {}", def.name, e);
                    faults::raise(FaultCode::SETTINGS_STORAGE);
                    None
                }
            };
            let loaded = validate(def, stored);
            if loaded.bad {
                defmt::warn!(
                    "settings: {} = {} out of range {}..={}; using default {}",
                    def.name,
                    stored.unwrap_or(0),
                    def.min,
                    def.max,
                    def.default
                );
                faults::raise(FaultCode::SETTINGS_INVALID);
            }
            settings.load(def.key, loaded.value);
        }
        Self {
            map: Some(map),
            settings,
        }
    }

    pub fn get(&self, key: u8) -> Option<i32> {
        self.settings.get(key)
    }

    /// Change a setting; it reaches flash at a later `flush`.
    pub fn set(&mut self, key: u8, value: i32) -> Result<(), SetError> {
        self.settings.set(key, value)
    }

    /// Write changed settings if the rate limit allows. Call every second or
    /// so. Blocks the executor for the flash write (tens of ms when a
    /// sector is erased).
    pub async fn flush(&mut self) {
        let Some(map) = self.map.as_mut() else { return };
        let now = now_ms();
        let due: heapless::Vec<(u8, i32), N> = self.settings.due(now).collect();
        let mut buf = [0u8; ITEM_BUF];
        for (key, value) in due {
            match map.store_item(&mut buf, &key, &value).await {
                Ok(()) => self.settings.written(key, value, now),
                Err(e) => {
                    defmt::error!("settings: writing key {} failed: {}", key, e);
                    faults::raise(FaultCode::SETTINGS_STORAGE);
                }
            }
        }
    }
}
