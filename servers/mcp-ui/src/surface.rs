//! Surface AST shape and deterministic construction helpers.
//!
//! A surface is stored as an opaque JSON object so node kinds that this server
//! does not know about survive compose/patch/read round-trips. The envelope is
//! always normalised to:
//!
//! ```json
//! {"type":"surface","id":"...","rev":1,"title":"...","nodes":[...]}
//! ```
//!
//! Known node kinds are `text`, `markdown`, `table`, `form`, `chart`, `button`,
//! `image` and `code`. `ui.converse` also emits a `converse` node when it is
//! given an existing surface URI; that node is deliberately not special-cased
//! anywhere else.

use std::fmt;

use serde_json::{Value, json};

pub const SURFACE_URI_PREFIX: &str = "ui://surface/";
pub const SURFACE_MIME_TYPE: &str = "application/json";

/// Errors produced by surface construction and mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceError {
    /// The supplied AST was not an object with a `nodes` array.
    InvalidAst(String),
    /// The RFC 6902 patch could not be decoded or applied.
    InvalidPatch(String),
    /// No surface exists for the requested id.
    SurfaceNotFound(String),
}

impl SurfaceError {
    /// Stable machine-readable discriminator used in tool error results.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidAst(_) => "invalid_ast",
            Self::InvalidPatch(_) => "invalid_patch",
            Self::SurfaceNotFound(_) => "surface_not_found",
        }
    }
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAst(message) => write!(f, "invalid surface AST: {message}"),
            Self::InvalidPatch(message) => write!(f, "invalid JSON patch: {message}"),
            Self::SurfaceNotFound(id) => write!(f, "surface not found: {id}"),
        }
    }
}

impl std::error::Error for SurfaceError {}

/// Canonical resource URI for a surface id.
pub fn surface_uri(id: &str) -> String {
    format!("{SURFACE_URI_PREFIX}{id}")
}

/// Extract the surface id from a canonical resource URI.
pub fn surface_id_from_uri(uri: &str) -> Option<&str> {
    uri.strip_prefix(SURFACE_URI_PREFIX)
        .filter(|id| !id.is_empty())
}

/// Normalise an AST object into the surface envelope, preserving unknown fields
/// and node kinds.
pub fn normalize_surface(id: &str, ast: Value, rev: u64) -> Result<Value, SurfaceError> {
    let Value::Object(mut object) = ast else {
        return Err(SurfaceError::InvalidAst(
            "the AST must be a JSON object".to_string(),
        ));
    };

    match object.get("nodes") {
        Some(Value::Array(_)) => {}
        Some(_) => {
            return Err(SurfaceError::InvalidAst(
                "`nodes` must be a JSON array".to_string(),
            ));
        }
        None => {
            object.insert("nodes".to_string(), Value::Array(Vec::new()));
        }
    }

    object.insert("type".to_string(), Value::String("surface".to_string()));
    object.insert("id".to_string(), Value::String(id.to_string()));
    object.insert("rev".to_string(), Value::from(rev));
    object
        .entry("title".to_string())
        .or_insert_with(|| Value::String(String::new()));

    Ok(Value::Object(object))
}

/// Build the deterministic surface produced by `ui.converse`.
///
/// Purpose becomes a text node, key facts become a markdown list, and an
/// optional source surface URI becomes a trailing `converse` node. The id is
/// derived from the inputs with FNV-1a so repeated calls with the same inputs
/// produce byte-identical surfaces without a clock or random source.
pub fn converse_surface(purpose: &str, key_facts: &[String], surface_uri: Option<&str>) -> Value {
    let id = deterministic_converse_id(purpose, key_facts, surface_uri);
    let facts_markdown = key_facts
        .iter()
        .map(|fact| format!("- {fact}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut nodes = vec![
        json!({"type": "text", "text": purpose}),
        json!({"type": "markdown", "text": facts_markdown}),
    ];

    if let Some(uri) = surface_uri {
        nodes.push(json!({
            "type": "converse",
            "surface_uri": uri,
            "purpose": purpose,
            "key_facts": key_facts,
        }));
    }

    json!({
        "type": "surface",
        "id": id,
        "rev": 1,
        "title": purpose,
        "nodes": nodes,
    })
}

fn deterministic_converse_id(
    purpose: &str,
    key_facts: &[String],
    surface_uri: Option<&str>,
) -> String {
    let mut seed = Vec::new();
    seed.extend_from_slice(purpose.as_bytes());
    seed.push(0xff);
    for fact in key_facts {
        seed.extend_from_slice(fact.as_bytes());
        seed.push(0xfe);
    }
    if let Some(uri) = surface_uri {
        seed.extend_from_slice(uri.as_bytes());
    }
    format!("converse-{:016x}", fnv1a64(&seed))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_envelope_and_preserves_unknown_nodes() {
        let ast = json!({
            "title": "Demo",
            "nodes": [
                {"type": "text", "text": "hello"},
                {"type": "future-widget", "payload": {"kept": true}}
            ],
            "extra": "kept"
        });

        let surface = normalize_surface("demo", ast, 1).unwrap();

        assert_eq!(surface["type"], "surface");
        assert_eq!(surface["id"], "demo");
        assert_eq!(surface["rev"], 1);
        assert_eq!(surface["title"], "Demo");
        assert_eq!(surface["extra"], "kept");
        assert_eq!(surface["nodes"][1]["type"], "future-widget");
        assert_eq!(surface["nodes"][1]["payload"]["kept"], true);
    }

    #[test]
    fn converse_is_deterministic_and_optional_node_is_appended() {
        let facts = vec!["alpha".to_string(), "beta".to_string()];
        let first = converse_surface("explain", &facts, Some("ui://surface/old"));
        let second = converse_surface("explain", &facts, Some("ui://surface/old"));

        assert_eq!(first, second);
        assert_eq!(first["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(first["nodes"][2]["type"], "converse");
        assert_eq!(first["nodes"][2]["surface_uri"], "ui://surface/old");
    }
}
