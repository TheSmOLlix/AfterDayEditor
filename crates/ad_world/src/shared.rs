//! What the scripts of the host tell the scripts on all computers.

/// Longest text and name that is passed on.
pub const MAX_SHARED_TEXT: usize = 200;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum SharedValue {
    Number(f64),
    Text(String),
    Flag(bool),
}
