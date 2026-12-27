use crate::status;
use rmcp::{
    ServerHandler, ServiceExt,
    model::*,
    object,
    service::{RequestContext, RoleServer},
};

const URI: &str = concat!("ui://", env!("CARGO_PKG_NAME"), "/status");
const TITLE: &str = "Android Emulators";
const STATUS: &str = "android_emulator_status";
const SCREENSHOT: &str = "android_emulator_screenshot";
const MIME: &str = "text/html;profile=mcp-app";

struct Panel(String);

pub async fn serve(html: String) -> anyhow::Result<()> {
    Panel(html)
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}

fn policy() -> MetaObject {
    MetaObject(object!({"ui":{"csp":{"connectDomains":[],"resourceDomains":[]}}}))
}

fn readonly() -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(true)
        .destructive(false)
        .open_world(false)
}

impl ServerHandler for Panel {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_resources()
                .enable_tools()
                .build(),
        )
        .with_server_info(Implementation::new(
            concat!(env!("CARGO_PKG_NAME"), "-status"),
            env!("CARGO_PKG_VERSION"),
        ))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new(URI, TITLE)
                .with_mime_type(MIME)
                .with_meta(policy()),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri != URI {
            return Err(ErrorData::resource_not_found("Unknown panel", None));
        }
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(&self.0, URI)
                .with_mime_type(MIME)
                .with_meta(policy()),
        ])
        .into())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let status = Tool::new(STATUS, "Read Android emulator inventory, ADB connectivity and readiness without changing device state.",
            object!({"type":"object","properties":{},"additionalProperties":false}))
            .with_title(TITLE).with_annotations(readonly())
            .with_meta(MetaObject(object!({"ui":{"resourceUri":URI},"openai/ui":{"entrypoints":[{"type":"global"}]}})));
        let screenshot = Tool::new(SCREENSHOT,"Capture the selected emulator screen only when requested in the panel.",
            object!({"type":"object","properties":{"serial":{"type":"string"}},"required":["serial"],"additionalProperties":false}))
            .with_annotations(readonly()).with_meta(MetaObject(object!({"ui":{"resourceUri":URI,"visibility":["app"]}})));
        Ok(ListToolsResult::with_all_items(vec![status, screenshot]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let result = match request.name.as_ref() {
            STATUS if args.is_empty() => status::snapshot().await.map(|snapshot| {
                let text = TextContent::new(snapshot.to_string())
                    .with_annotations(Annotations::default().with_audience(vec![Role::Assistant]));
                let mut result = CallToolResult::success(vec![ContentBlock::Text(text)]);
                result.structured_content = Some(snapshot);
                result
            }),
            SCREENSHOT if args.len() == 1 => {
                let serial = args
                    .get("serial")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ErrorData::invalid_params("Expected serial", None))?;
                status::screenshot(serial)
                    .await
                    .map(|png| CallToolResult::success(vec![ContentBlock::image(png, "image/png")]))
            }
            _ => {
                return Err(ErrorData::invalid_params(
                    "Unknown tool or invalid arguments",
                    None,
                ));
            }
        };
        Ok(result
            .unwrap_or_else(|e| CallToolResult::error(vec![ContentBlock::text(e.to_string())]))
            .into())
    }
}
