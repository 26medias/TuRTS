//! The script state: plain data only (design 9, 14.2).
//!
//! The host keeps the state as a Rust tree between calls. For each call it builds a fresh Rune
//! value from the tree, and after the call it reads the returned value back into a tree with the
//! checks of design 14.2 (plain data, depth, nodes, bytes). Because the tree is the only copy,
//! a call that faults cannot change the state: the host just keeps the tree it had.

use std::collections::BTreeMap;

use rune::alloc::borrow::TryToOwned;
use rune::runtime::{Object, RuntimeError, TypeHash, Value};

use crate::limits::{STATE_MAX_BYTES, STATE_MAX_DEPTH, STATE_MAX_NODES};

/// A plain value: an integer, a float, a bool, a string, a list, or an object with string keys.
#[derive(Clone, Debug, PartialEq)]
pub enum PlainValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    List(Vec<PlainValue>),
    Object(BTreeMap<String, PlainValue>),
}

/// Why a Rune value is not a valid state: the path of the first bad node and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateError {
    pub path: String,
    pub reason: String,
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.reason)
    }
}

/// What the walk counts, so that one object cannot pass the size checks by being wide.
struct Walk {
    nodes: usize,
    bytes: usize,
}

impl PlainValue {
    /// Read a Rune value. Fails on a node that is not plain data, on a depth over 64, on more than
    /// 100,000 nodes, or on more than 1 MiB of text and node overhead.
    pub fn from_rune(value: &Value) -> Result<PlainValue, StateError> {
        let mut walk = Walk { nodes: 0, bytes: 0 };
        read(value, "state", 0, &mut walk)
    }

    /// Build the Rune value of this tree.
    pub fn to_rune(&self) -> Result<Value, RuntimeError> {
        Ok(match self {
            PlainValue::Int(i) => rune::to_value(*i)?,
            PlainValue::Float(f) => rune::to_value(*f)?,
            PlainValue::Bool(b) => rune::to_value(*b)?,
            PlainValue::Str(s) => rune::to_value(s.clone())?,
            PlainValue::List(items) => {
                let mut list = rune::alloc::Vec::try_with_capacity(items.len())?;
                for item in items {
                    list.try_push(item.to_rune()?)?;
                }
                Value::vec(list)?
            }
            PlainValue::Object(map) => {
                let mut object = Object::new();
                for (key, item) in map {
                    object.insert(key.as_str().try_to_owned()?, item.to_rune()?)?;
                }
                Value::new(object)?
            }
        })
    }

    /// The number of nodes of the tree.
    pub fn nodes(&self) -> usize {
        match self {
            PlainValue::List(items) => 1 + items.iter().map(PlainValue::nodes).sum::<usize>(),
            PlainValue::Object(map) => 1 + map.values().map(PlainValue::nodes).sum::<usize>(),
            _ => 1,
        }
    }
}

/// The size that a node counts: an integer or a float is 8 bytes. 100,000 nodes are 800,000 bytes,
/// so the node limit and the byte limit of design 14.2 can both be reached.
const NODE_BYTES: usize = 8;

fn read(
    value: &Value,
    path: &str,
    depth: usize,
    walk: &mut Walk,
) -> Result<PlainValue, StateError> {
    let bad = |reason: String| StateError {
        path: path.to_string(),
        reason,
    };
    if depth > STATE_MAX_DEPTH {
        return Err(bad(format!("deeper than {STATE_MAX_DEPTH} levels")));
    }
    walk.nodes += 1;
    walk.bytes += NODE_BYTES;
    if walk.nodes > STATE_MAX_NODES {
        return Err(bad(format!("more than {STATE_MAX_NODES} nodes")));
    }
    if walk.bytes > STATE_MAX_BYTES {
        return Err(bad(format!("more than {STATE_MAX_BYTES} bytes")));
    }
    let hash = value.type_hash();
    if hash == i64::HASH {
        return value
            .as_integer::<i64>()
            .map(PlainValue::Int)
            .map_err(|_| bad("an integer that does not fit 64 bits".to_string()));
    }
    if hash == u64::HASH {
        return value
            .as_integer::<i64>()
            .map(PlainValue::Int)
            .map_err(|_| bad("an unsigned integer over the signed 64 bit range".to_string()));
    }
    if hash == f64::HASH {
        return rune::from_value::<f64>(value.clone())
            .map(PlainValue::Float)
            .map_err(|e| bad(e.to_string()));
    }
    if hash == bool::HASH {
        return rune::from_value::<bool>(value.clone())
            .map(PlainValue::Bool)
            .map_err(|e| bad(e.to_string()));
    }
    if hash == rune::alloc::String::HASH || hash == String::HASH {
        let text = value.borrow_string_ref().map_err(|e| bad(e.to_string()))?;
        walk.bytes += text.len();
        if walk.bytes > STATE_MAX_BYTES {
            return Err(bad(format!("more than {STATE_MAX_BYTES} bytes")));
        }
        return Ok(PlainValue::Str(text.to_string()));
    }
    if hash == rune::runtime::Vec::HASH {
        let list = value
            .borrow_ref::<rune::runtime::Vec>()
            .map_err(|e| bad(e.to_string()))?;
        let mut out = Vec::with_capacity(list.len().min(1024));
        for (index, item) in list.iter().enumerate() {
            out.push(read(item, &format!("{path}[{index}]"), depth + 1, walk)?);
        }
        return Ok(PlainValue::List(out));
    }
    if hash == Object::HASH {
        let object = value
            .borrow_ref::<Object>()
            .map_err(|e| bad(e.to_string()))?;
        let mut out = BTreeMap::new();
        for (key, item) in object.iter() {
            walk.bytes += key.len();
            let item_path = format!("{path}.{key}");
            out.insert(
                key.as_str().to_string(),
                read(item, &item_path, depth + 1, walk)?,
            );
        }
        return Ok(PlainValue::Object(out));
    }
    Err(bad(format!(
        "a {} is not plain data (use integers, floats, bools, strings, lists and objects)",
        value.type_info()
    )))
}
