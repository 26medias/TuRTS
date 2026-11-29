//! The script state: plain data only (design 9, 14.2).
//!
//! The host keeps the state as a Rust tree between calls. For each call it builds a fresh Rune
//! value from the tree, and after the call it reads the returned value back into a tree with the
//! checks of design 14.2 (plain data, depth, nodes, bytes). Because the tree is the only copy,
//! a call that faults cannot change the state: the host just keeps the tree it had.

use std::collections::BTreeMap;

use rune::alloc::borrow::TryToOwned;
use rune::runtime::{Object, RuntimeError, TypeHash, Value};

use crate::limits::{
    MAX_ERROR_PATH_BYTES, STATE_MAX_BYTES, STATE_MAX_DEPTH, STATE_MAX_NODES, cut_text,
};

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
        read(value, 0, &mut walk).map_err(Failure::into_error)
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

/// One step of the path of a node. The path text is built only when the check fails, so a walk
/// that passes costs no text for the path (a path of 30 keys of 16 KiB, built for each of 55,000
/// nodes, took seconds).
enum Step {
    Index(usize),
    Key(String),
}

/// The failure of the walk: the reason, and the steps from the failed node up to the root (the
/// walk adds one step for each level that it leaves).
struct Failure {
    reason: String,
    steps: Vec<Step>,
}

impl Failure {
    fn new(reason: String) -> Self {
        Failure {
            reason,
            steps: Vec::new(),
        }
    }

    fn at(mut self, step: Step) -> Self {
        self.steps.push(step);
        self
    }

    fn into_error(self) -> StateError {
        let mut path = String::from("state");
        for step in self.steps.iter().rev() {
            match step {
                Step::Index(index) => path.push_str(&format!("[{index}]")),
                Step::Key(key) => {
                    path.push('.');
                    path.push_str(key);
                }
            }
        }
        StateError {
            path: cut_text(&path, MAX_ERROR_PATH_BYTES),
            reason: self.reason,
        }
    }
}

fn read(value: &Value, depth: usize, walk: &mut Walk) -> Result<PlainValue, Failure> {
    let bad = |reason: String| Failure::new(reason);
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
            out.push(read(item, depth + 1, walk).map_err(|f| f.at(Step::Index(index)))?);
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
            if walk.bytes > STATE_MAX_BYTES {
                return Err(bad(format!("more than {STATE_MAX_BYTES} bytes")));
            }
            let plain = read(item, depth + 1, walk)
                .map_err(|f| f.at(Step::Key(key.as_str().to_string())))?;
            out.insert(key.as_str().to_string(), plain);
        }
        return Ok(PlainValue::Object(out));
    }
    Err(bad(format!(
        "a {} is not plain data (use integers, floats, bools, strings, lists and objects)",
        value.type_info()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn list(items: Vec<Value>) -> Value {
        let mut out = rune::alloc::Vec::new();
        for item in items {
            out.try_push(item).unwrap();
        }
        Value::vec(out).unwrap()
    }

    fn object(key: &str, item: Value) -> Value {
        let mut object = Object::new();
        object.insert(key.try_to_owned().unwrap(), item).unwrap();
        Value::new(object).unwrap()
    }

    /// 66,667 nodes that one list shares, under 31 nested objects with keys of 16 KiB: the most
    /// that the state limits allow for nodes times key bytes (1,041,240 bytes of 1,048,576).
    fn path_bomb() -> Value {
        let ints = |count: usize| list((0..count).map(|_| rune::to_value(0i64).unwrap()).collect());
        let a = ints(10);
        let b = list(vec![a; 10]);
        let c = list(vec![b; 10]);
        let d = list(vec![c; 10]);
        let mut node = list(vec![d; 6]);
        let key = "k".repeat(16 * 1024);
        for level in 0..31 {
            node = object(&format!("{key}{level}"), node);
        }
        node
    }

    /// The walk must cost time in proportion to the nodes and the bytes that it counts. The old
    /// walk built the full path text for each node: 31 keys of 16 KiB for each of 66,667 nodes
    /// (about 34 GB of text) took 0.8 s here, and 1.7 s to 7 s in the server under load. This test is red on that walk and green on the walk with a stack of steps.
    #[test]
    fn the_walk_of_a_path_bomb_is_bounded_in_time() {
        let value = path_bomb();
        let start = Instant::now();
        let result = PlainValue::from_rune(&value);
        let took = start.elapsed();
        assert!(result.is_ok(), "{result:?}");
        eprintln!("walk time {took:?}");
        assert!(took < Duration::from_millis(150), "the walk took {took:?}");
    }

    #[test]
    fn the_walk_of_a_state_of_100000_nodes_is_bounded_in_time() {
        let value = list(
            (0..99_990)
                .map(|i| rune::to_value(i as i64).unwrap())
                .collect(),
        );
        let start = Instant::now();
        let result = PlainValue::from_rune(&value);
        let took = start.elapsed();
        assert!(result.is_ok(), "{result:?}");
        eprintln!("walk time {took:?}");
        assert!(took < Duration::from_millis(150), "the walk took {took:?}");
    }

    /// 2^17 - 1 nodes by sharing: 1,048,568 bytes, so the byte limit does not stop it. Only the
    /// count of nodes does. This test is red when the node count is removed.
    #[test]
    fn a_shared_list_of_131071_nodes_stops_at_the_node_limit() {
        let mut value = list(Vec::new());
        for _ in 0..16 {
            value = list(vec![value.clone(), value]);
        }
        let error = PlainValue::from_rune(&value).unwrap_err();
        assert!(error.reason.contains("nodes"), "{error}");
    }

    /// The path of a failure is still complete, and is built from the steps.
    #[test]
    fn a_failure_names_the_path_of_the_bad_node() {
        let bad = rune::to_value(()).unwrap();
        let value = object(
            "a",
            list(vec![rune::to_value(1i64).unwrap(), object("b", bad)]),
        );
        let error = PlainValue::from_rune(&value).unwrap_err();
        assert_eq!(error.path, "state.a[1].b", "{error}");
    }

    /// A bad node under 30 keys of 16 KiB: the path of the error was 491,761 bytes (the stats file was
    /// rewritten with it each second). It is cut to 1 KiB, and keeps its start and its end. Red when
    /// the path is not cut (the length), or when the cut keeps only one end.
    #[test]
    fn the_path_of_a_failure_under_long_keys_is_cut_to_one_kib() {
        let mut node = object("leaf", rune::to_value(()).unwrap());
        let key = "k".repeat(16 * 1024);
        for level in 0..30 {
            node = object(&format!("{key}{level:02}"), node);
        }
        let error = PlainValue::from_rune(&node).unwrap_err();
        assert!(
            error.path.len() <= MAX_ERROR_PATH_BYTES,
            "{}",
            error.path.len()
        );
        assert!(error.path.starts_with("state.kkkk"), "the start stays");
        assert!(error.path.ends_with(".leaf"), "the end stays");
        assert!(error.path.contains("bytes cut"), "the cut is marked");
        assert!(error.to_string().len() < MAX_ERROR_PATH_BYTES + 400);
    }

    /// The cut never splits a character, and a short text is not changed.
    #[test]
    fn cut_text_keeps_both_ends_and_whole_characters() {
        assert_eq!(cut_text("short", 128), "short");
        let text = "é".repeat(5_000);
        let cut = cut_text(&text, 512);
        assert!(cut.len() <= 512, "{}", cut.len());
        assert!(cut.starts_with('é') && cut.ends_with('é'));
        assert!(cut.contains("bytes cut"));
    }

    /// The key bytes count too: keys alone can pass the limit of the bytes.
    #[test]
    fn keys_count_against_the_byte_limit() {
        let key = "k".repeat(1 << 19);
        let mut value = rune::to_value(0i64).unwrap();
        for level in 0..3 {
            value = object(&format!("{key}{level}"), value);
        }
        let error = PlainValue::from_rune(&value).unwrap_err();
        assert!(error.reason.contains("bytes"), "{error}");
    }
}
