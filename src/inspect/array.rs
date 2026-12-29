//! Select one row while validating the complete JSON array.

use super::{Profile, Result as InspectResult, parse_row};
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::Cell,
    io::{self, BufRead, BufReader, Read},
};

pub(super) fn from_slice(bytes: &[u8], index: usize) -> InspectResult<Profile> {
    // The caller already bounded the whole file. Streaming inputs need a per-row limit.
    select_row(serde_json::Deserializer::from_slice(bytes), index, None)
}

struct BoundedInput<'a, R> {
    reader: R,
    remaining: &'a Cell<u64>,
}

impl<R: Read> Read for BoundedInput<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let length = bytes.len().min(self.remaining.get() as usize);
        if length == 0 && !bytes.is_empty() {
            if self.reader.read(&mut [0])? == 0 {
                return Ok(0);
            }
            return Err(io::Error::other("array element exceeds 64 MiB limit"));
        }
        let read = self.reader.read(&mut bytes[..length])?;
        self.remaining.set(self.remaining.get() - read as u64);
        Ok(read)
    }
}

pub(super) fn read_array(reader: impl Read, index: usize, limit: u64) -> InspectResult<Profile> {
    let mut reader = BufReader::new(reader);
    let mut leading = 0;
    loop {
        match reader.fill_buf()?.first() {
            Some(b' ' | b'\t' | b'\r' | b'\n') if leading < limit => {
                reader.consume(1);
                leading += 1;
            }
            Some(b'[') => break,
            _ => {
                return Err(
                    "input exceeds 64 MiB limit; for one local Run, set --single-run-mib".into(),
                );
            }
        }
    }
    let remaining = Cell::new(limit);
    let deserializer = serde_json::Deserializer::from_reader(BoundedInput {
        reader,
        remaining: &remaining,
    });
    select_row(deserializer, index, Some((&remaining, limit)))
}

fn select_row<'de, R: serde_json::de::Read<'de>>(
    mut deserializer: serde_json::Deserializer<R>,
    index: usize,
    budget: Option<(&Cell<u64>, u64)>,
) -> InspectResult<Profile> {
    let mut row =
        serde::Deserializer::deserialize_seq(&mut deserializer, SelectedRow { index, budget })?;
    if let Some((remaining, limit)) = budget {
        remaining.set(limit);
    }
    deserializer.end()?;
    parse_row(row.as_mut().ok_or("run index is out of range")?)
}

struct SelectedRow<'a> {
    index: usize,
    budget: Option<(&'a Cell<u64>, u64)>,
}

impl<'de> serde::de::Visitor<'de> for SelectedRow<'_> {
    type Value = Option<Value>;
    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("an array of runs")
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut rows: A) -> Result<Self::Value, A::Error> {
        let mut selected = None;
        let mut index = 0;
        loop {
            if let Some((remaining, limit)) = self.budget {
                remaining.set(limit);
            }
            if index == self.index {
                selected = rows.next_element::<Value>()?;
                if selected.is_none() {
                    break;
                }
            } else if rows.next_element::<CheckedValue>()?.is_none() {
                break;
            }
            index += 1;
        }
        Ok(selected)
    }
}

// IgnoredAny can skip malformed UTF-8 and out-of-range numbers. Ask Serde
// to decode every token, without allocating a tree for each unselected run.
struct CheckedValue;

impl<'de> Deserialize<'de> for CheckedValue {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        input.deserialize_any(CheckedValue)
    }
}

impl<'de> serde::de::Visitor<'de> for CheckedValue {
    type Value = Self;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut items: A) -> Result<Self, A::Error> {
        while items.next_element::<Self>()?.is_some() {}
        Ok(self)
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut fields: A) -> Result<Self, A::Error> {
        while fields.next_entry::<Self, Self>()?.is_some() {}
        Ok(self)
    }
}
