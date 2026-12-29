//! serde_json::Value normally keeps the last copy of a duplicate key.
//! Apply the same limits to discarded subtrees and JSON inside a string.

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::{BAD, StatusCode};

pub(super) fn parse(bytes: &[u8]) -> Result<Value, StatusCode> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = Depth(8).deserialize(&mut de).map_err(|_| BAD)?;
    de.end().map_err(|_| BAD)?;
    Ok(value)
}

#[derive(Clone, Copy)]
struct Depth(u8);

impl Depth {
    fn child<E: Error>(self) -> Result<Self, E> {
        self.0.checked_sub(1).map(Self).ok_or_else(|| E::custom("too deep"))
    }
}

impl<'de> DeserializeSeed<'de> for Depth {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Depth {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a bounded JSON value")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let child = self.child()?;
        let mut result = Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let serde_json::map::Entry::Vacant(slot) = result.entry(name) else {
                return Err(Error::custom("duplicate key"));
            };
            slot.insert(map.next_value_seed(child)?);
        }
        Ok(Value::Object(result))
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let child = self.child()?;
        let mut result = Vec::new();
        while let Some(value) = seq.next_element_seed(child)? {
            result.push(value);
        }
        Ok(Value::Array(result))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E: Error>(self, value: f64) -> Result<Value, E> {
        Number::from_f64(value).map(Value::Number).ok_or_else(|| Error::custom("not finite"))
    }
}
