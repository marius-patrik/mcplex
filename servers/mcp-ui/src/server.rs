//! rmcp server implementation for `ui.*` tools and `ui://surface/<id>` resources.

use std::{
    future::Future,
    sync::{Arc, Mutex},
};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    handler::server::common::schema_for_input,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject,
        ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ServerCapabilities,
        ServerConfig, Tool,
    },
    service::{MaybeSendFuture, RequestContext},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    store::SurfaceStore,
    surface::{SURFACE_MIME_TYPE, SurfaceError, surface_id_from_uri, surface_uri},
};

#[derive(Debug, Deserialize, JsonSchema)]
struct ComposeArgs {
    /// Stable identifier used in `ui://surface/<id>`.
    surface_id: String,
    /// Surface AST object. Unknown node kinds are preserved verbatim.
    ast: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PatchArgs {
    /// Surface to patch.
    surface_id: String,
    /// RFC 6902 JSON Patch operation array.
    patch: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ConverseArgs {
    /// Why the user is being spoken to.
    purpose: String,
    /// Facts that must appear in the generated surface.
    key_facts: Vec<String>,
    /// Optional existing surface URI to reference from a `converse` node.
    #[serde(default)]
    surface_uri: Option<String>,
}

/// MCP server exposing the generative UI surface contract.
#[derive(Clone, Default)]
pub struct UiServer {
    store: Arc<Mutex<SurfaceStore>>,
}

impl UiServer {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_store<T>(&self, f: impl FnOnce(&mut SurfaceStore) -> T) -> T {
        let mut store = self
            .store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut store)
    }

    fn with_store_ref<T>(&self, f: impl FnOnce(&SurfaceStore) -> T) -> T {
        let store = self
            .store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&store)
    }

    fn dispatch_tool(&self, name: &str, arguments: JsonObject) -> CallToolResponse {
        match name {
            "ui.compose" => match decode::<ComposeArgs>(arguments) {
                Ok(args) => self.compose(args),
                Err(error) => argument_error(error),
            },
            "ui.patch" => match decode::<PatchArgs>(arguments) {
                Ok(args) => self.patch(args),
                Err(error) => argument_error(error),
            },
            "ui.converse" => match decode::<ConverseArgs>(arguments) {
                Ok(args) => self.converse(args),
                Err(error) => argument_error(error),
            },
            other => {
                CallToolResult::error(vec![ContentBlock::text(format!("unknown tool: {other}"))])
                    .into()
            }
        }
    }

    fn compose(&self, args: ComposeArgs) -> CallToolResponse {
        let result = self.with_store(|store| store.compose(&args.surface_id, args.ast));
        match result {
            Ok(uri) => CallToolResult::structured(json!({ "uri": uri })).into(),
            Err(error) => surface_error(error),
        }
    }

    fn patch(&self, args: PatchArgs) -> CallToolResponse {
        let result = self.with_store(|store| store.patch(&args.surface_id, &args.patch));
        match result {
            Ok((uri, rev)) => CallToolResult::structured(json!({ "uri": uri, "rev": rev })).into(),
            Err(error) => surface_error(error),
        }
    }

    fn converse(&self, args: ConverseArgs) -> CallToolResponse {
        let uri = self.with_store(|store| {
            store.converse(&args.purpose, &args.key_facts, args.surface_uri.as_deref())
        });
        CallToolResult::structured(json!({ "uri": uri })).into()
    }

    fn list_resources_impl(&self) -> ListResourcesResult {
        let resources = self.with_store_ref(|store| {
            store
                .iter()
                .map(|(id, surface)| {
                    let mut resource =
                        Resource::new(surface_uri(id), id).with_mime_type(SURFACE_MIME_TYPE);
                    if let Some(title) = surface.get("title").and_then(Value::as_str)
                        && !title.is_empty()
                    {
                        resource = resource.with_title(title);
                    }
                    resource
                })
                .collect::<Vec<_>>()
        });
        ListResourcesResult::with_all_items(resources)
    }

    fn read_resource_impl(&self, uri: &str) -> Result<ReadResourceResponse, McpError> {
        let id = surface_id_from_uri(uri).ok_or_else(|| {
            McpError::resource_not_found(format!("not a ui surface URI: {uri}"), None)
        })?;

        let surface = self
            .with_store_ref(|store| store.get(id).cloned())
            .ok_or_else(|| {
                McpError::resource_not_found(format!("surface not found: {id}"), None)
            })?;

        let text = serde_json::to_string(&surface).map_err(|error| {
            McpError::internal_error(
                "failed to serialise surface",
                Some(json!({ "reason": error.to_string() })),
            )
        })?;

        let contents = ResourceContents::text(text, uri).with_mime_type(SURFACE_MIME_TYPE);
        Ok(ReadResourceResult::new(vec![contents]).into())
    }
}

impl ServerHandler for UiServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_instructions(
            "Generative UI surfaces: compose, patch and converse, then read ui://surface/<id>.",
        )
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, McpError>> + MaybeSendFuture + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(build_tools())))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + MaybeSendFuture + '_ {
        let response = self.dispatch_tool(&request.name, request.arguments.unwrap_or_default());
        std::future::ready(Ok(response))
    }

    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListResourcesResult, McpError>> + MaybeSendFuture + '_ {
        std::future::ready(Ok(self.list_resources_impl()))
    }

    fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ReadResourceResponse, McpError>> + MaybeSendFuture + '_ {
        std::future::ready(self.read_resource_impl(&request.uri))
    }
}

fn build_tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "ui.compose",
            "Store a surface AST at revision 1 and return its ui:// resource URI.",
            schema_for_input::<ComposeArgs>().expect("compose schema is an object"),
        ),
        Tool::new(
            "ui.patch",
            "Apply an RFC 6902 patch to a surface, bump its revision, and return the URI and revision.",
            schema_for_input::<PatchArgs>().expect("patch schema is an object"),
        ),
        Tool::new(
            "ui.converse",
            "Build a deterministic prose surface from a purpose and key facts.",
            schema_for_input::<ConverseArgs>().expect("converse schema is an object"),
        ),
    ]
}

fn decode<T: serde::de::DeserializeOwned>(arguments: JsonObject) -> Result<T, serde_json::Error> {
    serde_json::from_value(Value::Object(arguments))
}

fn argument_error(error: serde_json::Error) -> CallToolResponse {
    CallToolResult::structured_error(json!({
        "error": "invalid_arguments",
        "message": error.to_string(),
    }))
    .into()
}

fn surface_error(error: SurfaceError) -> CallToolResponse {
    CallToolResult::structured_error(json!({
        "error": error.kind(),
        "message": error.to_string(),
    }))
    .into()
}
