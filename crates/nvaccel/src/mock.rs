//! Recording [`AcceleratorPort`] for tests and for a userspace harness.
//!
//! The mock performs nothing: it records what the ported logic asked for, lets a
//! test inject the answers `NVGspControl` would give, and exposes the property log
//! so a golden test can assert keys, order, types and values.

use crate::agdc::OverrideSource;
use crate::ports::{
    AcceleratorPort, FlipCopy, IoReturn, PortError, Property, PropertyValue, RingProgress, Service,
    ServiceToken, StampClient, StampRegion, VblankClient,
};

/// An owned copy of one published value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// `OSNumber` with its declared width.
    Number {
        /// Value.
        value: u64,
        /// Width the source passed.
        bits: u8,
    },
    /// `OSBoolean`.
    Bool(bool),
    /// `OSData`.
    Data(Vec<u8>),
    /// C string.
    Text(String),
    /// `OSDictionary` of booleans.
    DictBools(Vec<(&'static str, bool)>),
}

/// One `setProperty` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedProperty {
    /// Exact key.
    pub key: &'static str,
    /// Owned value.
    pub value: Recorded,
}

/// Records every port call; answers come from the fields.
#[derive(Debug, Default)]
pub struct MockPort {
    /// `start` was called.
    pub started: bool,
    /// `stop` was called.
    pub stopped: bool,
    /// Properties in publication order (last write wins for lookups).
    pub properties: Vec<RecordedProperty>,
    /// `removeProperty` keys.
    pub removed: Vec<&'static str>,
    /// Injected `start` failure.
    pub start_error: Option<PortError>,
    /// Registered vblank clients, in NVGspControl slot order.
    pub vblank: Vec<VblankClient>,
    /// Registered stamp client.
    pub stamp_client: Option<StampClient>,
    /// Flips submitted, in order.
    pub flips: Vec<FlipCopy>,
    /// Answer for each `submit_flip`; the last entry repeats.
    pub flip_results: Vec<IoReturn>,
    /// Answer for `ring_progress`.
    pub ring_progress: Option<RingProgress>,
    /// Answer for `stamp_region`.
    pub stamp_region: Option<StampRegion>,
    /// Count of `nvgsp-boot-hold-release`.
    pub boot_hold_releases: u32,
    /// Gamma tables passed to `nvgsp-gamma-set`.
    pub gamma_tables: Vec<Vec<u16>>,
    /// `NVGspControl-agdc-711` entries.
    pub agdc_overrides: Vec<(u32, Vec<u8>)>,
    /// `OSNumber` properties the accelerator may read.
    pub numbers: Vec<(&'static str, u64)>,
    /// `OSBoolean` properties the accelerator may read.
    pub flags: Vec<(&'static str, bool)>,
    /// `/options` NVRAM switches.
    pub nvram: Vec<(&'static str, bool)>,
}

impl MockPort {
    /// Empty mock.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keys published so far, in order.
    #[must_use]
    pub fn published_keys(&self) -> Vec<&'static str> {
        self.properties.iter().map(|p| p.key).collect()
    }

    /// Last published value for `key`.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&RecordedProperty> {
        self.properties.iter().rev().find(|p| p.key == key)
    }

    /// Last published number and its width.
    #[must_use]
    pub fn number(&self, key: &str) -> Option<(u64, u8)> {
        match self.property(key)?.value {
            Recorded::Number { value, bits } => Some((value, bits)),
            _ => None,
        }
    }

    /// Last published boolean.
    #[must_use]
    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.property(key)?.value {
            Recorded::Bool(v) => Some(v),
            _ => None,
        }
    }

    /// Last published text.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        match &self.property(key)?.value {
            Recorded::Text(v) => Some(v),
            _ => None,
        }
    }

    /// Last published data.
    #[must_use]
    pub fn data(&self, key: &str) -> Option<&[u8]> {
        match &self.property(key)?.value {
            Recorded::Data(v) => Some(v),
            _ => None,
        }
    }

    /// Keys removed so far.
    #[must_use]
    pub fn removed_keys(&self) -> Vec<&'static str> {
        self.removed.clone()
    }

    /// Inject a number the accelerator can read.
    pub fn set_number(&mut self, key: &'static str, value: u64) {
        self.numbers.retain(|(k, _)| *k != key);
        self.numbers.push((key, value));
    }

    /// Inject a boolean the accelerator can read.
    pub fn set_flag(&mut self, key: &'static str, value: bool) {
        self.flags.retain(|(k, _)| *k != key);
        self.flags.push((key, value));
    }

    /// Inject a NVRAM switch.
    pub fn set_nvram(&mut self, key: &'static str, value: bool) {
        self.nvram.retain(|(k, _)| *k != key);
        self.nvram.push((key, value));
    }
}

impl AcceleratorPort for MockPort {
    fn start(&mut self, _provider: ServiceToken) -> Result<(), PortError> {
        if let Some(e) = self.start_error {
            return Err(e);
        }
        self.started = true;
        Ok(())
    }

    fn stop(&mut self) {
        self.stopped = true;
    }

    fn publish(&mut self, property: Property<'_>) {
        let value = match property.value {
            PropertyValue::Number { value, bits } => Recorded::Number { value, bits },
            PropertyValue::Bool(v) => Recorded::Bool(v),
            PropertyValue::Data(bytes) => Recorded::Data(bytes.to_vec()),
            PropertyValue::Text(text) => Recorded::Text(text.to_string()),
            PropertyValue::DictBools(members) => Recorded::DictBools(members.to_vec()),
        };
        self.properties.push(RecordedProperty {
            key: property.key,
            value,
        });
    }

    fn remove(&mut self, key: &'static str) {
        self.removed.push(key);
    }

    fn register_vblank(&mut self, client: VblankClient) -> IoReturn {
        if self.vblank.len() >= crate::stamp::MAX_VBLANK_CLIENTS {
            return IoReturn::NoResources;
        }
        self.vblank.push(client);
        IoReturn::Success
    }

    fn unregister_vblank(&mut self, client: VblankClient) -> IoReturn {
        match self.vblank.iter().position(|c| *c == client) {
            Some(i) => {
                self.vblank.remove(i);
                IoReturn::Success
            }
            None => IoReturn::NoResources,
        }
    }

    fn register_stamp(&mut self, client: StampClient) -> IoReturn {
        self.stamp_client = if client.function == 0 {
            None
        } else {
            Some(client)
        };
        IoReturn::Success
    }

    fn submit_flip(&mut self, flip: &FlipCopy) -> IoReturn {
        self.flips.push(*flip);
        if self.flip_results.is_empty() {
            return IoReturn::Success;
        }
        let i = (self.flips.len() - 1).min(self.flip_results.len() - 1);
        self.flip_results[i]
    }

    fn read_number(&mut self, _service: Service, key: &'static str) -> Option<u64> {
        self.numbers
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    }

    fn read_flag(&mut self, _service: Service, key: &'static str) -> Option<bool> {
        self.flags.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    fn read_nvram_flag(&mut self, key: &'static str) -> Option<bool> {
        self.nvram.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    fn ring_progress(&mut self) -> Option<RingProgress> {
        self.ring_progress
    }

    fn stamp_region(&mut self) -> Option<StampRegion> {
        self.stamp_region
    }

    fn boot_hold_release(&mut self) -> IoReturn {
        self.boot_hold_releases += 1;
        IoReturn::Success
    }

    fn gamma_set(&mut self, table: &[u16]) -> IoReturn {
        self.gamma_tables.push(table.to_vec());
        IoReturn::Success
    }

    fn agdc_711_override(&mut self, sub: u32) -> Option<Vec<u8>> {
        self.agdc_overrides
            .iter()
            .find(|(s, _)| *s == sub)
            .map(|(_, d)| d.clone())
    }
}

impl OverrideSource for MockPort {
    fn sub_override(&mut self, sub: u32) -> Option<Vec<u8>> {
        self.agdc_711_override(sub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::Property;

    #[test]
    fn records_keys_types_and_values() {
        let mut port = MockPort::new();
        port.publish(Property::u64("a", 7));
        port.publish(Property::u32("b", 9));
        port.publish(Property::bool("c", true));
        port.publish(Property::text("d", "text"));
        port.publish(Property::data("e", &[1, 2, 3]));
        assert_eq!(port.published_keys(), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(port.number("a"), Some((7, 64)));
        assert_eq!(port.number("b"), Some((9, 32)));
        assert_eq!(port.flag("c"), Some(true));
        assert_eq!(port.text("d"), Some("text"));
        assert_eq!(port.data("e"), Some(&[1u8, 2, 3][..]));
    }

    #[test]
    fn last_write_wins_for_lookups_but_the_log_keeps_every_call() {
        let mut port = MockPort::new();
        port.publish(Property::u64("k", 1));
        port.publish(Property::u64("k", 2));
        assert_eq!(port.published_keys().len(), 2);
        assert_eq!(port.number("k"), Some((2, 64)));
    }

    #[test]
    fn vblank_registration_is_bounded() {
        let mut port = MockPort::new();
        let c = VblankClient {
            function: 1,
            reference: 2,
        };
        for _ in 0..4 {
            assert!(port.register_vblank(c).is_success());
        }
        assert_eq!(port.register_vblank(c), IoReturn::NoResources);
        assert_eq!(port.unregister_vblank(c), IoReturn::Success);
        assert_eq!(port.vblank.len(), 3);
    }

    #[test]
    fn flip_results_repeat_the_last_entry() {
        let mut port = MockPort::new();
        port.flip_results = vec![IoReturn::Unsupported, IoReturn::Success];
        let f = crate::flip::flip_copy(1, 4, 1, 4, 8, 4);
        assert_eq!(port.submit_flip(&f), IoReturn::Unsupported);
        assert_eq!(port.submit_flip(&f), IoReturn::Success);
        assert_eq!(port.submit_flip(&f), IoReturn::Success);
        assert_eq!(port.flips.len(), 3);
    }

    #[test]
    fn injected_values_are_read_back() {
        let mut port = MockPort::new();
        port.set_number("n", 5);
        port.set_flag("f", true);
        port.set_nvram("v", false);
        assert_eq!(port.read_number(Service::GspControl, "n"), Some(5));
        assert_eq!(port.read_number(Service::Pci, "n"), Some(5));
        assert_eq!(port.read_flag(Service::GspControl, "f"), Some(true));
        assert_eq!(port.read_nvram_flag("v"), Some(false));
        assert_eq!(port.read_flag(Service::GspControl, "missing"), None);
    }
}
