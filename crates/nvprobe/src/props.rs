//! The Rust side of `IOService::setProperty`.
//!
//! The probe kexts publish their survey as IOKit properties. The property
//! *key* and the property *size argument* are part of the observable contract:
//! `ioreg -l` prints `"{key}" = <value>` and the size decides whether the value
//! is a one-byte, two-byte, four-byte, eight-byte integer, an `OSBoolean`, or
//! an `OSData` blob. [`Width`] keeps that distinction explicit so tests can
//! catch a port that widens or narrows a key.
//!
//! `setProperty` replaces an existing value for the same key, so the bag
//! assigns in place; the order of [`PropertyBag::iter`] is insertion order.

/// The size argument a probe passes to `setProperty`, or the blob length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    U8,
    U16,
    U32,
    U64,
    /// `setProperty(key, bool)`; IOKit stores an `OSBoolean`, no size argument.
    Bool,
    /// `setProperty(key, bytes, len)`; the length is the value's length.
    Bytes(usize),
}

impl Width {
    /// Number of bytes the value occupies, or `None` for an `OSBoolean`.
    pub const fn bytes(self) -> Option<usize> {
        match self {
            Width::U8 => Some(1),
            Width::U16 => Some(2),
            Width::U32 => Some(4),
            Width::U64 => Some(8),
            Width::Bool => None,
            Width::Bytes(len) => Some(len),
        }
    }

    pub const fn is_bool(self) -> bool {
        matches!(self, Width::Bool)
    }
}

/// A property value with the width it was published with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropValue {
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    Bool(bool),
    Bytes(Vec<u8>),
}

impl PropValue {
    pub fn width(&self) -> Width {
        match self {
            PropValue::U8(_) => Width::U8,
            PropValue::U16(_) => Width::U16,
            PropValue::U32(_) => Width::U32,
            PropValue::U64(_) => Width::U64,
            PropValue::Bool(_) => Width::Bool,
            PropValue::Bytes(bytes) => Width::Bytes(bytes.len()),
        }
    }

    /// Integer payload widened to `u64`; `None` for booleans and blobs.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            PropValue::U8(v) => Some(u64::from(*v)),
            PropValue::U16(v) => Some(u64::from(*v)),
            PropValue::U32(v) => Some(u64::from(*v)),
            PropValue::U64(v) => Some(*v),
            PropValue::Bool(_) | PropValue::Bytes(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PropValue::Bool(v) => Some(*v),
            _ => None,
        }
    }
}

impl From<u8> for PropValue {
    fn from(v: u8) -> Self {
        PropValue::U8(v)
    }
}

impl From<u16> for PropValue {
    fn from(v: u16) -> Self {
        PropValue::U16(v)
    }
}

impl From<u32> for PropValue {
    fn from(v: u32) -> Self {
        PropValue::U32(v)
    }
}

impl From<u64> for PropValue {
    fn from(v: u64) -> Self {
        PropValue::U64(v)
    }
}

impl From<bool> for PropValue {
    fn from(v: bool) -> Self {
        PropValue::Bool(v)
    }
}

/// Ordered key/value store with IOKit replacement semantics.
#[derive(Clone, Debug, Default)]
pub struct PropertyBag {
    entries: Vec<(String, PropValue)>,
}

impl PropertyBag {
    pub fn new() -> Self {
        Self::default()
    }

    /// Publish `value` under `key`, replacing a previous value in place.
    /// Returns the replaced value, if any.
    pub fn set(&mut self, key: &str, value: PropValue) -> Option<PropValue> {
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| k == key) {
            return Some(std::mem::replace(&mut slot.1, value));
        }
        self.entries.push((key.to_string(), value));
        None
    }

    pub fn set_u8(&mut self, key: &str, value: u8) {
        self.set(key, PropValue::U8(value));
    }

    pub fn set_u16(&mut self, key: &str, value: u16) {
        self.set(key, PropValue::U16(value));
    }

    pub fn set_u32(&mut self, key: &str, value: u32) {
        self.set(key, PropValue::U32(value));
    }

    pub fn set_u64(&mut self, key: &str, value: u64) {
        self.set(key, PropValue::U64(value));
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.set(key, PropValue::Bool(value));
    }

    pub fn set_bytes(&mut self, key: &str, value: Vec<u8>) {
        self.set(key, PropValue::Bytes(value));
    }

    pub fn get(&self, key: &str) -> Option<&PropValue> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Exact-width accessor: a key published as `U8` is not readable as `U16`.
    pub fn get_u8(&self, key: &str) -> Option<u8> {
        match self.get(key)? {
            PropValue::U8(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_u16(&self, key: &str) -> Option<u16> {
        match self.get(key)? {
            PropValue::U16(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_u32(&self, key: &str) -> Option<u32> {
        match self.get(key)? {
            PropValue::U8(v) => Some(u32::from(*v)),
            PropValue::U16(v) => Some(u32::from(*v)),
            PropValue::U32(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        self.get(key)?.as_u64()
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key)?.as_bool()
    }

    pub fn get_bytes(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            PropValue::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &PropValue)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_of_each_variant() {
        assert_eq!(PropValue::U8(1).width(), Width::U8);
        assert_eq!(PropValue::U16(1).width(), Width::U16);
        assert_eq!(PropValue::U32(1).width(), Width::U32);
        assert_eq!(PropValue::U64(1).width(), Width::U64);
        assert_eq!(PropValue::Bool(true).width(), Width::Bool);
        assert_eq!(Width::Bool.bytes(), None);
        assert_eq!(Width::Bytes(0x100000).bytes(), Some(0x100000));
    }

    #[test]
    fn set_replaces_in_place_and_keeps_order() {
        let mut bag = PropertyBag::new();
        bag.set_u32("a", 1);
        bag.set_u32("b", 2);
        let old = bag.set("a", PropValue::U32(3));
        assert_eq!(old, Some(PropValue::U32(1)));
        assert_eq!(bag.get_u32("a"), Some(3));
        assert_eq!(bag.keys().collect::<Vec<_>>(), vec!["a", "b"]);
    }
}
