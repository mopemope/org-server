use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::watcher::OrgCache;
use anyhow::{Context, Result as AnyResult};
use rmcp::{
    ErrorData as McpError, Json,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    serde::{Deserialize, Serialize},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use tokio::fs;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};
use walkdir::WalkDir;

use crate::{
    config::Config,
    file_resolver::{FileResolver, FileResolverError},
};

#[derive(Clone)]
pub struct OrgMcpServer {
    file_resolver: Arc<FileResolver>,
    org_paths: Vec<PathBuf>, // Changed from Arc<Vec<PathBuf>>
    tool_router: ToolRouter<Self>,
    state: OrgCache,
}

impl OrgMcpServer {
    pub fn new(file_resolver: Arc<FileResolver>, config: &Config, state: OrgCache) -> Self {
        let org_paths = config
            .org_path
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();

        Self {
            file_resolver,
            org_paths, // No longer Arc::new
            tool_router: Self::tool_router(),
            state,
        }
    }

    fn resolve_relative_path(&self, path: &Path) -> String {
        for base in self.org_paths.iter() {
            if let Ok(relative) = path.strip_prefix(base) {
                return relative.display().to_string();
            }
        }
        path.display().to_string()
    }

    async fn collect_search_matches(
        &self,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> AnyResult<Vec<SearchMatch>> {
        const MAX_MATCHES: usize = 100;
        let limit = limit.clamp(1, MAX_MATCHES);
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };

        let mut matches = Vec::new();
        'path_loop: for base in self.org_paths.iter() {
            for entry in WalkDir::new(base).into_iter().filter_map(Result::ok) {
                if !entry.file_type().is_file() {
                    continue;
                }
                if entry.path().extension().and_then(|ext| ext.to_str()) != Some("org") {
                    continue;
                }

                let path = entry.into_path();
                let Ok(file) = tokio::fs::File::open(&path).await else {
                    warn!(file = %path.display(), "Failed to open org file while searching");
                    continue;
                };

                // Use BufReader to prevent OOM on very large org files
                let mut reader = tokio::io::BufReader::new(file);
                let relative = self.resolve_relative_path(&path);

                let mut line_buf = String::new();
                let mut idx = 1;

                use tokio::io::AsyncBufReadExt;
                while let Ok(bytes) = reader.read_line(&mut line_buf).await {
                    if bytes == 0 {
                        break; // EOF
                    }

                    let haystack = if case_sensitive {
                        line_buf.to_string()
                    } else {
                        line_buf.to_lowercase()
                    };

                    if haystack.contains(&needle) {
                        matches.push(SearchMatch {
                            file: relative.clone(),
                            line: idx,
                            snippet: line_buf.trim().to_string(),
                        });
                        if matches.len() >= limit {
                            break 'path_loop;
                        }
                    }

                    line_buf.clear(); // Reuse the string allocation
                    idx += 1;
                }

                if matches.len() >= limit {
                    break 'path_loop;
                }
            }
        }

        debug!(%query, results = matches.len(), "search completed");
        Ok(matches)
    }

    /// Walk all managed org files by reading from the in-memory cache.
    async fn walk_org_files(&self) -> Vec<(org_parser::Org, PathBuf)> {
        let state = self.state.read().await;
        state
            .iter()
            .map(|(path, org)| (org.clone(), path.clone()))
            .collect::<Vec<(org_parser::Org, PathBuf)>>()
    }
}

pub struct McpServerHandle {
    cancel_token: CancellationToken,
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.cancel_token.cancel();
    }
}

pub async fn start_mcp_server(
    host: &str,
    port: u16,
    file_resolver: Arc<FileResolver>,
    config: &Config,
    cache: OrgCache,
) -> AnyResult<McpServerHandle> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    let bind = listener.local_addr()?;
    let handler = OrgMcpServer::new(file_resolver, config, cache);
    let ct = CancellationToken::new();
    let session_manager = Arc::new(LocalSessionManager::default());

    let service = StreamableHttpService::new(
        move || Ok(handler.clone()),
        session_manager,
        StreamableHttpServerConfig::default()
            .enforce_origin_validation()
            .with_allowed_origins(config.mcp_allowed_origins.clone())
            .with_sse_keep_alive(None)
            .with_cancellation_token(ct.child_token())
            .with_allowed_hosts(
                ["localhost", "127.0.0.1", "::1", host]
                    .into_iter()
                    .chain(config.mcp_allowed_hosts.iter().map(String::as_str)),
            ),
    );

    let router = axum::Router::new()
        .route(MCP_SSE_PATH, axum::routing::any_service(service.clone()))
        .route(MCP_POST_PATH, axum::routing::any_service(service));

    info!(
        address = %bind,
        sse_endpoint = MCP_SSE_PATH,
        post_endpoint = MCP_POST_PATH,
        "MCP server listening"
    );

    tokio::spawn({
        let ct = ct.clone();
        async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move { ct.cancelled_owned().await })
                .await;
        }
    });

    Ok(McpServerHandle { cancel_token: ct })
}

#[tool_router]
impl OrgMcpServer {
    #[tool(
        name = "search_org_files",
        description = "Search managed Org files for a query string and return matching lines."
    )]
    async fn search_org_files(
        &self,
        params: Parameters<SearchOrgFilesParams>,
    ) -> Result<Json<SearchOrgFilesResponse>, McpError> {
        let params = params.0;
        let query = params.query.trim();
        if query.is_empty() {
            return Err(McpError::invalid_params("query must not be empty", None));
        }

        let limit = params.limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
        let matches = self
            .collect_search_matches(query, params.case_sensitive, limit)
            .await
            .map_err(|err| McpError::internal_error(err.to_string(), None))?;

        Ok(Json(SearchOrgFilesResponse { matches }))
    }

    #[tool(
        name = "get_org_file_content",
        description = "Return the raw content of an Org file managed by the server."
    )]
    async fn get_org_file_content(
        &self,
        params: Parameters<GetOrgFileParams>,
    ) -> Result<Json<OrgFileContent>, McpError> {
        let params = params.0;
        let path = params.path.trim();
        if path.is_empty() {
            return Err(McpError::invalid_params("path must not be empty", None));
        }

        let resolved = self
            .file_resolver
            .resolve_file(path)
            .await
            .map_err(map_resolver_error)?;

        let content = fs::read_to_string(&resolved)
            .await
            .with_context(|| format!("Failed to read org file: {}", resolved.display()))
            .map_err(|err| McpError::internal_error(err.to_string(), None))?;

        Ok(Json(OrgFileContent {
            path: self.resolve_relative_path(&resolved),
            content,
        }))
    }

    #[tool(
        name = "list_todos",
        description = "List TODO items from managed Org files, optionally filtered by keyword (e.g., TODO, DONE)."
    )]
    async fn list_todos(
        &self,
        params: Parameters<ListTodosParams>,
    ) -> Result<Json<ListTodosResponse>, McpError> {
        let params = params.0;
        let keyword_filter = params
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut todos = Vec::new();

        for (org, path) in self.walk_org_files().await {
            self.collect_todos(&org.sections, &mut todos, &path, keyword_filter);
        }

        Ok(Json(ListTodosResponse { todos }))
    }

    #[tool(
        name = "get_agenda",
        description = "Get upcoming SCHEDULED and DEADLINE items from managed Org files."
    )]
    async fn get_agenda(
        &self,
        params: Parameters<GetAgendaParams>,
    ) -> Result<Json<GetAgendaResponse>, McpError> {
        let params = params.0;
        let days = params.days.unwrap_or(7).min(3650);
        let mut items = Vec::new();
        let now = jiff::ZonedDateTime::now().datetime();
        let max_date = now + std::time::Duration::from_secs(days as u64 * 86400);

        for (org, path) in self.walk_org_files().await {
            let file = self.resolve_relative_path(&path);
            let window = now..=max_date;
            for stamp in &org.scheduling {
                if let Some(item) = agenda_item(stamp, &file, None, &window) {
                    items.push(item);
                }
            }
            Self::collect_agenda(&org.sections, &mut items, &file, &window);
        }

        Ok(Json(GetAgendaResponse { items }))
    }

    #[tool(
        name = "search_by_tag",
        description = "Search Org files for sections with a specific tag."
    )]
    async fn search_by_tag(
        &self,
        params: Parameters<SearchByTagParams>,
    ) -> Result<Json<SearchByTagResponse>, McpError> {
        let params = params.0;
        let tag = params.tag.trim();
        if tag.is_empty() {
            return Err(McpError::invalid_params("tag must not be empty", None));
        }

        let mut results = Vec::new();

        for (org, path) in self.walk_org_files().await {
            self.collect_by_tag(&org.sections, &mut results, &path, tag);
        }

        Ok(Json(SearchByTagResponse { results }))
    }

    fn collect_todos(
        &self,
        sections: &[org_parser::Section],
        todos: &mut Vec<TodoItem>,
        file_path: &Path,
        keyword_filter: Option<&str>,
    ) {
        for section in sections {
            if let Some(ref status) = section.todo_status
                && keyword_filter.is_none_or(|filter| status.eq_ignore_ascii_case(filter))
            {
                let rel_path = self.resolve_relative_path(file_path);
                todos.push(TodoItem {
                    file: rel_path,
                    line: section.pos.line,
                    headline: section.title.trim().to_string(),
                    keyword: status.clone(),
                });
            }
            self.collect_todos(&section.sections, todos, file_path, keyword_filter);
        }
    }

    fn collect_agenda(
        sections: &[org_parser::Section],
        items: &mut Vec<AgendaItem>,
        file: &str,
        window: &std::ops::RangeInclusive<jiff::civil::DateTime>,
    ) {
        for section in sections {
            for stamp in &section.scheduling {
                if let Some(item) = agenda_item(stamp, file, Some(section.pos.line), window) {
                    items.push(item);
                }
            }
            Self::collect_agenda(&section.sections, items, file, window);
        }
    }

    fn collect_by_tag(
        &self,
        sections: &[org_parser::Section],
        results: &mut Vec<TaggedSection>,
        file_path: &Path,
        tag: &str,
    ) {
        for section in sections {
            if section.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                let rel_path = self.resolve_relative_path(file_path);
                results.push(TaggedSection {
                    file: rel_path,
                    line: section.pos.line,
                    headline: section.title.trim().to_string(),
                    tags: section.tags.clone(),
                    todo_status: section.todo_status.clone(),
                    priority: section.priority.clone(),
                });
            }
            self.collect_by_tag(&section.sections, results, file_path, tag);
        }
    }

    #[tool(
        name = "update_todo_status",
        description = "Update the TODO status of a specific headline in an Org file."
    )]
    async fn update_todo_status(
        &self,
        params: Parameters<UpdateTodoStatusParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_update_todo_status(&resolved, &params.target, &params.new_status)
            .await
        {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }

    #[tool(
        name = "append_task",
        description = "Append a new task (headline) to the end of an Org file."
    )]
    async fn append_task(
        &self,
        params: Parameters<AppendTaskParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_append_task(
            &resolved,
            &params.title,
            params.status.as_deref(),
            params.tags.as_deref(),
        )
        .await
        {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }

    #[tool(
        name = "update_scheduling",
        description = "Update or add a SCHEDULED or DEADLINE timestamp directly below a headline."
    )]
    async fn update_scheduling(
        &self,
        params: Parameters<UpdateSchedulingParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_update_scheduling(
            &resolved,
            &params.target,
            &params.scheduling_type,
            &params.timestamp,
        )
        .await
        {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }

    #[tool(
        name = "insert_content",
        description = "Insert content at the start of a headline body, after planning and properties."
    )]
    async fn insert_content(
        &self,
        params: Parameters<InsertContentParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_insert_content(&resolved, &params.target, &params.content).await {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }

    #[tool(
        name = "update_headline",
        description = "Replace a headline title and body, preserving planning, properties and children."
    )]
    async fn update_headline(
        &self,
        params: Parameters<UpdateHeadlineParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_update_headline(
            &resolved,
            &params.target,
            &params.new_title,
            &params.new_body,
        )
        .await
        {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }

    #[tool(
        name = "delete_headline",
        description = "Delete a specific headline and its descendants."
    )]
    async fn delete_headline(
        &self,
        params: Parameters<DeleteHeadlineParams>,
    ) -> Result<Json<WriteResponse>, McpError> {
        let params = params.0;
        let resolved = self
            .file_resolver
            .resolve_file(&params.filepath)
            .await
            .map_err(map_resolver_error)?;

        match crate::edit::do_delete_headline(&resolved, &params.target).await {
            Ok(msg) => Ok(Json(WriteResponse {
                success: true,
                message: msg,
            })),
            Err(e) => Err(map_edit_error(e)),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl rmcp::ServerHandler for OrgMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("org-server-mcp", env!("CARGO_PKG_VERSION"))
                    .with_title("Org Server MCP")
                    .with_description("Org Server MCP"),
            )
            .with_instructions("Search and inspect Org-mode files managed by org-server.")
    }
}

fn agenda_item(
    stamp: &org_parser::Scheduling,
    file: &str,
    headline_line: Option<usize>,
    window: &std::ops::RangeInclusive<jiff::civil::DateTime>,
) -> Option<AgendaItem> {
    let (kind, pos, title, date) = match stamp {
        org_parser::Scheduling::Scheduled(pos, title, date) => ("SCHEDULED", pos, title, date),
        org_parser::Scheduling::Deadline(pos, title, date) => ("DEADLINE", pos, title, date),
    };
    let time = org_parser::reminder::parse_scheduling_datetime(date)?;
    window.contains(&time).then(|| AgendaItem {
        file: file.into(),
        line: headline_line.unwrap_or(pos.line),
        headline: title.trim().into(),
        item_type: kind.into(),
        date: date.clone(),
    })
}

const DEFAULT_SEARCH_LIMIT: usize = 20;
const MCP_SSE_PATH: &str = "/mcp/sse";
const MCP_POST_PATH: &str = "/mcp/message";

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchOrgFilesParams {
    pub query: String,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub case_sensitive: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchMatch {
    pub file: String,
    pub line: usize,
    pub snippet: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchOrgFilesResponse {
    pub matches: Vec<SearchMatch>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct GetOrgFileParams {
    pub path: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct OrgFileContent {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ListTodosParams {
    #[serde(default)]
    pub keyword: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct TodoItem {
    pub file: String,
    pub line: usize,
    pub headline: String,
    pub keyword: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ListTodosResponse {
    pub todos: Vec<TodoItem>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct GetAgendaParams {
    // Number of days to include in the agenda, starting from today
    #[serde(default)]
    pub days: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct AgendaItem {
    pub file: String,
    pub line: usize,
    pub headline: String,
    pub item_type: String, // "SCHEDULED" or "DEADLINE"
    pub date: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct GetAgendaResponse {
    pub items: Vec<AgendaItem>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchByTagParams {
    pub tag: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct TaggedSection {
    pub file: String,
    pub line: usize,
    pub headline: String,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todo_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchByTagResponse {
    pub results: Vec<TaggedSection>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct UpdateTodoStatusParams {
    pub filepath: String,
    pub target: crate::edit::TargetEntry,
    pub new_status: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct AppendTaskParams {
    pub filepath: String,
    pub title: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct UpdateSchedulingParams {
    pub filepath: String,
    pub target: crate::edit::TargetEntry,
    pub scheduling_type: String, // "SCHEDULED" or "DEADLINE"
    pub timestamp: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct InsertContentParams {
    pub filepath: String,
    pub target: crate::edit::TargetEntry,
    pub content: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct UpdateHeadlineParams {
    pub filepath: String,
    pub target: crate::edit::TargetEntry,
    pub new_title: String,
    pub new_body: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct DeleteHeadlineParams {
    pub filepath: String,
    pub target: crate::edit::TargetEntry,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct WriteResponse {
    pub success: bool,
    pub message: String,
}

fn map_edit_error(err: anyhow::Error) -> McpError {
    if err.is::<crate::edit::TargetError>() {
        McpError::invalid_params(err.to_string(), None)
    } else {
        McpError::internal_error(err.to_string(), None)
    }
}

fn map_resolver_error(err: FileResolverError) -> McpError {
    match err {
        FileResolverError::AmbiguousPath { .. } => McpError::invalid_params(err.to_string(), None),
        FileResolverError::InvalidPath { message } => McpError::invalid_params(message, None),
        FileResolverError::FileNotFound { filepath } => {
            McpError::invalid_params(format!("Org file not found: {}", filepath), None)
        }
        FileResolverError::InvalidFileExtension => {
            McpError::invalid_params("Only .org files are accessible", None)
        }
        FileResolverError::PathTraversalDetected => {
            McpError::invalid_params("Path traversal detected", None)
        }
        FileResolverError::AbsolutePathNotAllowed => {
            McpError::invalid_params("Absolute paths are not allowed", None)
        }
        FileResolverError::IoError { source } => McpError::internal_error(source.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn build_test_config(base: &Path) -> Config {
        Config {
            org_path: vec![base.display().to_string()],
            server_port: 3000,
            server_host: "127.0.0.1".to_string(),
            mcp_host: "127.0.0.1".to_string(),
            mcp_port: 3001,
            mcp_allowed_hosts: vec![],
            mcp_allowed_origins: vec![],
        }
    }

    #[tokio::test]
    async fn search_returns_matches() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let org_path = temp_dir.path().join("notes.org");
        tokio::fs::write(
            &org_path,
            "* TODO Finish report\nSome random line\n* DONE Review report\n",
        )
        .await?;

        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));
        let server = OrgMcpServer::new(resolver, &config, OrgCache::default());

        let matches = server.collect_search_matches("TODO", false, 10).await?;

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].file, "notes.org");
        assert_eq!(matches[0].line, 1);
        assert!(matches[0].snippet.contains("TODO"));

        Ok(())
    }

    #[tokio::test]
    async fn get_org_file_returns_content() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let org_path = temp_dir.path().join("tasks.org");
        tokio::fs::write(&org_path, "* TODO Write tests\n").await?;

        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));
        let server = OrgMcpServer::new(Arc::clone(&resolver), &config, OrgCache::default());

        let result = server
            .get_org_file_content(Parameters(GetOrgFileParams {
                path: "tasks.org".to_string(),
            }))
            .await
            .unwrap();

        assert_eq!(result.0.path, "tasks.org");
        assert!(result.0.content.contains("Write tests"));

        Ok(())
    }

    #[tokio::test]
    async fn update_todo_status_updates_file() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let org_path = temp_dir.path().join("write.org");
        tokio::fs::write(&org_path, "* TODO First Task\n* WAITING Second Task\n").await?;

        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));
        let server = OrgMcpServer::new(Arc::clone(&resolver), &config, OrgCache::default());

        let result = server
            .update_todo_status(Parameters(UpdateTodoStatusParams {
                filepath: "write.org".to_string(),
                target: crate::edit::TargetEntry::Line {
                    line_number: 1,
                    expected_title: None,
                },
                new_status: "DONE".to_string(),
            }))
            .await
            .unwrap();

        assert!(result.0.success);
        let content = tokio::fs::read_to_string(&org_path).await?;
        assert!(content.contains("* DONE First Task"));
        assert!(content.contains("* WAITING Second Task"));

        Ok(())
    }

    #[tokio::test]
    async fn append_task_adds_headline() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let org_path = temp_dir.path().join("append.org");
        tokio::fs::write(&org_path, "* TODO Original Task\n").await?;

        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));
        let server = OrgMcpServer::new(Arc::clone(&resolver), &config, OrgCache::default());

        let result = server
            .append_task(Parameters(AppendTaskParams {
                filepath: "append.org".to_string(),
                title: "New Inserted Task".to_string(),
                status: Some("TODO".to_string()),
                tags: Some(vec!["test".to_string(), "api".to_string()]),
            }))
            .await
            .unwrap();

        assert!(result.0.success);
        let content = tokio::fs::read_to_string(&org_path).await?;
        assert!(content.contains("* TODO Original Task"));
        assert!(content.contains("* TODO New Inserted Task :test:api:"));

        Ok(())
    }

    #[tokio::test]
    async fn update_scheduling_inserts_date() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let org_path = temp_dir.path().join("schedule.org");
        tokio::fs::write(&org_path, "* TODO Task to schedule\nSome description\n").await?;

        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));
        let server = OrgMcpServer::new(Arc::clone(&resolver), &config, OrgCache::default());

        let result = server
            .update_scheduling(Parameters(UpdateSchedulingParams {
                filepath: "schedule.org".to_string(),
                target: crate::edit::TargetEntry::Line {
                    line_number: 1,
                    expected_title: None,
                },
                scheduling_type: "SCHEDULED".to_string(),
                timestamp: "<2024-05-01 Wed 10:00>".to_string(),
            }))
            .await
            .unwrap();

        assert!(result.0.success);
        let content = tokio::fs::read_to_string(&org_path).await?;
        assert!(content.contains(
            "* TODO Task to schedule\nSCHEDULED: <2024-05-01 Wed 10:00>\nSome description"
        ));

        Ok(())
    }

    #[tokio::test]
    async fn agenda_includes_document_and_section_schedules() -> AnyResult<()> {
        let root = TempDir::new()?;
        let config = build_test_config(root.path());
        let path = root.path().join("team.org");
        let date =
            (jiff::ZonedDateTime::now().datetime() + std::time::Duration::from_secs(86400)).date();
        let body = format!("#+TITLE: Team\nSCHEDULED: <{date}>\n* Meeting\nDEADLINE: <{date}>\n");
        let org = org_parser::parse(&mut org_parser::Context::new(), &body)?;
        let cache = OrgCache::default();
        cache.write().await.insert(path, org);
        let server = OrgMcpServer::new(Arc::new(FileResolver::new(&config)), &config, cache);
        let agenda = server
            .get_agenda(Parameters(GetAgendaParams { days: Some(7) }))
            .await?;
        assert_eq!(agenda.0.items.len(), 2);
        assert_eq!(agenda.0.items[0].headline, "Team");
        assert_eq!(agenda.0.items[0].line, 2);
        assert_eq!(agenda.0.items[1].line, 3);
        Ok(())
    }

    #[tokio::test]
    async fn test_start_mcp_server() -> AnyResult<()> {
        let temp_dir = TempDir::new()?;
        let config = build_test_config(temp_dir.path());
        let resolver = Arc::new(FileResolver::new(&config));

        // Start server on an ephemeral port to avoid conflicts
        let handle = match super::start_mcp_server(
            "127.0.0.1",
            0,
            resolver,
            &config,
            OrgCache::default(),
        )
        .await
        {
            Ok(handle) => handle,
            Err(err) => {
                let is_permission_error = err
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
                    || err
                        .to_string()
                        .to_lowercase()
                        .contains("operation not permitted")
                    || err.to_string().to_lowercase().contains("permission denied");

                if is_permission_error {
                    eprintln!(
                        "Skipping test_start_mcp_server due to permission-restricted environment: {err}"
                    );
                    return Ok(());
                }
                return Err(err);
            }
        };

        // Ensure the server can start without error
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        // Test graceful cancellation on drop
        drop(handle);

        Ok(())
    }
}
