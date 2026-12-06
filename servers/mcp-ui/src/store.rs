//! In-memory surface store.
//!
//! Surfaces live for the lifetime of the process. The store is intentionally
//! independent of MCP transport types so the mutation rules can be tested
//! without a running server.

use std::collections::BTreeMap;

use json_patch::Patch;
use serde_json::Value;

use crate::surface::{SurfaceError, converse_surface, normalize_surface, surface_uri};

/// Revision-preserving collection of surfaces keyed by surface id.
#[derive(Debug, Default)]
pub struct SurfaceStore {
    surfaces: BTreeMap<String, Value>,
}

impl SurfaceStore {
    /// Store a new surface at revision 1. The AST is normalised, not replaced.
    pub fn compose(&mut self, surface_id: &str, ast: Value) -> Result<String, SurfaceError> {
        let surface = normalize_surface(surface_id, ast, 1)?;
        self.surfaces.insert(surface_id.to_string(), surface);
        Ok(surface_uri(surface_id))
    }

    /// Apply an RFC 6902 patch and bump the revision by exactly one.
    ///
    /// The patch is applied to a clone. A malformed or failing patch therefore
    /// leaves the stored surface untouched.
    pub fn patch(
        &mut self,
        surface_id: &str,
        patch_value: &Value,
    ) -> Result<(String, u64), SurfaceError> {
        let current = self
            .surfaces
            .get(surface_id)
            .ok_or_else(|| SurfaceError::SurfaceNotFound(surface_id.to_string()))?;
        let current_rev = current.get("rev").and_then(Value::as_u64).unwrap_or(1);

        let operations: Patch = serde_json::from_value(patch_value.clone())
            .map_err(|error| SurfaceError::InvalidPatch(error.to_string()))?;

        let mut next = current.clone();
        json_patch::patch(&mut next, &operations)
            .map_err(|error| SurfaceError::InvalidPatch(error.to_string()))?;

        let next_rev = current_rev + 1;
        let next = normalize_surface(surface_id, next, next_rev)?;
        self.surfaces.insert(surface_id.to_string(), next);

        Ok((surface_uri(surface_id), next_rev))
    }

    /// Build and store the deterministic `ui.converse` surface.
    pub fn converse(
        &mut self,
        purpose: &str,
        key_facts: &[String],
        source_surface_uri: Option<&str>,
    ) -> String {
        let surface = converse_surface(purpose, key_facts, source_surface_uri);
        let id = surface
            .get("id")
            .and_then(Value::as_str)
            .expect("converse_surface always sets an id")
            .to_string();
        let uri = surface_uri(&id);
        self.surfaces.insert(id, surface);
        uri
    }

    /// Borrow a stored surface AST.
    pub fn get(&self, surface_id: &str) -> Option<&Value> {
        self.surfaces.get(surface_id)
    }

    /// Iterate surfaces in stable id order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.surfaces
            .iter()
            .map(|(id, surface)| (id.as_str(), surface))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::surface::SURFACE_URI_PREFIX;

    fn sample_ast() -> Value {
        json!({
            "title": "Sample",
            "nodes": [
                {"type": "text", "text": "hello"},
                {"type": "unknown-kind", "value": 42}
            ]
        })
    }

    #[test]
    fn compose_round_trips_unknown_nodes_and_sets_rev_one() {
        let mut store = SurfaceStore::default();
        let uri = store.compose("sample", sample_ast()).unwrap();

        assert_eq!(uri, format!("{SURFACE_URI_PREFIX}sample"));
        let stored = store.get("sample").unwrap();
        assert_eq!(stored["type"], "surface");
        assert_eq!(stored["id"], "sample");
        assert_eq!(stored["rev"], 1);
        assert_eq!(stored["nodes"][1]["type"], "unknown-kind");
        assert_eq!(stored["nodes"][1]["value"], 42);
    }

    #[test]
    fn patch_bumps_revision_and_mutates_the_surface() {
        let mut store = SurfaceStore::default();
        store.compose("sample", sample_ast()).unwrap();

        let patch = json!([
            {"op": "add", "path": "/nodes/-", "value": {"type": "button", "label": "Go"}}
        ]);
        let (uri, rev) = store.patch("sample", &patch).unwrap();

        assert_eq!(uri, "ui://surface/sample");
        assert_eq!(rev, 2);
        let stored = store.get("sample").unwrap();
        assert_eq!(stored["rev"], 2);
        assert_eq!(stored["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(stored["nodes"][2]["label"], "Go");
    }

    #[test]
    fn invalid_patch_reports_typed_error_and_leaves_state_untouched() {
        let mut store = SurfaceStore::default();
        store.compose("sample", sample_ast()).unwrap();
        let before = store.get("sample").unwrap().clone();

        let patch = json!([
            {"op": "remove", "path": "/nodes/99"}
        ]);
        let error = store.patch("sample", &patch).unwrap_err();

        assert_eq!(error.kind(), "invalid_patch");
        assert_eq!(store.get("sample"), Some(&before));
    }

    #[test]
    fn converse_is_deterministic_and_appends_converse_node() {
        let mut first = SurfaceStore::default();
        let mut second = SurfaceStore::default();
        let facts = vec!["one".to_string(), "two".to_string()];

        let uri_a = first.converse("summarise", &facts, None);
        let uri_b = second.converse("summarise", &facts, None);

        assert_eq!(uri_a, uri_b);
        assert_eq!(
            first.get(uri_a.trim_start_matches(SURFACE_URI_PREFIX)),
            second.get(uri_b.trim_start_matches(SURFACE_URI_PREFIX))
        );

        let with_source = first.converse("summarise", &facts, Some(&uri_a));
        let id = with_source.trim_start_matches(SURFACE_URI_PREFIX);
        let surface = first.get(id).unwrap();
        assert_eq!(surface["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(surface["nodes"][2]["type"], "converse");
    }
}
