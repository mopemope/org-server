use crate::{
    api_error::{ApiError, ApiResult},
    config::Config,
    file_resolver::FileResolver,
    parse::parse_org_file,
};
use anyhow::Result;
use axum::{
    Router,
    extract::{Path, Query, State},
    response::Json as AxumJson,
    routing::{get, post},
};
use org_parser::JsonConversionConfig;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{debug, info, warn};

/// アプリケーション状態
#[derive(Clone)]
pub struct AppState {
    pub file_resolver: Arc<FileResolver>,
}

/// クエリパラメータ
#[derive(Debug, Deserialize)]
pub struct OrgFileQuery {
    /// 美しい整形を行うかどうか
    #[serde(default)]
    pub pretty: bool,
    /// 位置情報を含めるかどうか
    #[serde(default)]
    pub include_position: bool,
    /// 空のセクションを含めるかどうか
    #[serde(default = "default_include_empty_sections")]
    pub include_empty_sections: bool,
    /// 最大深度制限
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
}

fn default_include_empty_sections() -> bool {
    true
}

fn default_max_depth() -> usize {
    10
}

impl OrgFileQuery {
    /// JsonConversionConfigに変換
    pub fn to_json_config(&self) -> JsonConversionConfig {
        JsonConversionConfig {
            max_depth: self.max_depth,
            include_position: self.include_position,
            pretty_print: self.pretty,
            include_empty_sections: self.include_empty_sections,
        }
    }
}

/// Graceful shutdown signal handler
async fn shutdown_signal() {
    match tokio::signal::ctrl_c().await {
        Ok(()) => {
            info!("Received shutdown signal, shutting down gracefully...");
        }
        Err(err) => {
            tracing::error!("Failed to listen for shutdown signal: {}", err);
            // Fall through — without a signal we just let the future complete,
            // which will still trigger the shutdown path.
        }
    }
}

/// サーバー起動
pub async fn run_server(
    host: &str,
    port: u16,
    _config: Config,
    file_resolver: Arc<FileResolver>,
) -> Result<()> {
    let app_state = AppState { file_resolver };

    // build our application with routes
    let app = Router::new()
        .route("/", get(root))
        .route("/health", get(health))
        .route("/api/orgs/{*filepath}", get(get_org_file))
        .route("/api/edit/todo/{*filepath}", post(update_todo_status))
        .route("/api/edit/append/{*filepath}", post(append_task))
        .route("/api/edit/schedule/{*filepath}", post(update_scheduling))
        .route(
            "/api/edit/headline/insert/{*filepath}",
            post(insert_content_handler),
        )
        .route(
            "/api/edit/headline/update/{*filepath}",
            post(update_headline_handler),
        )
        .route(
            "/api/edit/headline/delete/{*filepath}",
            post(delete_headline_handler),
        )
        .with_state(app_state);

    // Try to bind to the specified port, with fallback options
    let mut current_port = port;
    let max_attempts = 10;

    for attempt in 0..max_attempts {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        match tokio::net::TcpListener::bind((host, current_port)).await {
            Ok(listener) => {
                if current_port != port {
                    warn!(
                        "Original port {} was in use, using port {} instead",
                        port, current_port
                    );
                }
                info!("Server starting on {}", listener.local_addr()?);
                info!("API endpoints:");
                info!("  GET /api/orgs/{{filepath}} - Get org file as JSON");
                info!("  GET /health - Health check");
                info!("  Example: GET /api/orgs/my-notes.org?pretty=true");
                info!("Press Ctrl+C to stop the server");
                axum::serve(listener, app)
                    .with_graceful_shutdown(shutdown_signal())
                    .await?;
                info!("Server shutdown complete");
                return Ok(());
            }
            Err(err) => {
                if err.kind() != std::io::ErrorKind::AddrInUse
                    || attempt == max_attempts - 1
                    || current_port == u16::MAX
                {
                    return Err(err.into());
                }
                warn!(
                    "Port {} is in use, trying port {}",
                    current_port,
                    current_port + 1
                );
                current_port += 1;
            }
        }
    }

    Err(anyhow::anyhow!(
        "failed to bind server after {} attempts starting at {}:{}",
        max_attempts,
        host,
        port
    ))
}

/// ルートハンドラー
async fn root() -> &'static str {
    "Org Server API\n\nAvailable endpoints:\n- GET /api/orgs/{filepath} - Get org file as JSON\n- GET /health - Health check"
}

/// ヘルスチェックハンドラー
async fn health() -> AxumJson<serde_json::Value> {
    AxumJson(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Orgファイル取得ハンドラー
async fn get_org_file(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    Query(query): Query<OrgFileQuery>,
) -> ApiResult<AxumJson<Box<serde_json::value::RawValue>>> {
    debug!("GET /api/orgs/{} with query: {:?}", filepath, query);

    // クエリパラメータの検証
    validate_query_parameters(&query)?;

    // ファイルパスの解決
    let resolved_path = state.file_resolver.resolve_file(&filepath).await?;
    debug!("Resolved file path: {}", resolved_path.display());

    // Orgファイルのパース
    let org = parse_org_file(&resolved_path)
        .await
        .map_err(|e| ApiError::FileParsing {
            message: format!("Failed to parse org file '{}': {}", filepath, e),
        })?;

    // JSON変換設定
    let json_config = query.to_json_config();
    debug!("JSON conversion config: {:?}", json_config);

    // JSON変換
    let json_string = org.to_json_with_config(&json_config)?;
    let raw_value = serde_json::value::RawValue::from_string(json_string).map_err(|e| {
        ApiError::JsonConversion {
            source: org_parser::JsonConversionError::SerializationError { source: e },
        }
    })?;

    debug!("Successfully converted org file to JSON: {}", filepath);
    Ok(AxumJson(raw_value))
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateTodoStatusRequest {
    pub target: crate::edit::TargetEntry,
    pub new_status: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct AppendTaskRequest {
    pub title: String,
    pub status: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateSchedulingRequest {
    pub target: crate::edit::TargetEntry,
    pub scheduling_type: String,
    pub timestamp: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct InsertContentRequest {
    pub target: crate::edit::TargetEntry,
    pub content: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateHeadlineRequest {
    pub target: crate::edit::TargetEntry,
    pub new_title: String,
    pub new_body: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct DeleteHeadlineRequest {
    pub target: crate::edit::TargetEntry,
}

#[derive(Debug, Serialize)]
pub struct WriteResponse {
    pub success: bool,
    pub message: String,
}

/// TODOステータス更新ハンドラー
async fn update_todo_status(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<UpdateTodoStatusRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/orgs/{}/todo", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_update_todo_status(&resolved, &payload.target, &payload.new_status).await
    {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// タスク追記ハンドラー
async fn append_task(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<AppendTaskRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/orgs/{}/append", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_append_task(
        &resolved,
        &payload.title,
        payload.status.as_deref(),
        payload.tags.as_deref(),
    )
    .await
    {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// スケジューリング更新ハンドラー
async fn update_scheduling(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<UpdateSchedulingRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/orgs/{}/schedule", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_update_scheduling(
        &resolved,
        &payload.target,
        &payload.scheduling_type,
        &payload.timestamp,
    )
    .await
    {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// コンテンツ挿入ハンドラー
async fn insert_content_handler(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<InsertContentRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/edit/headline/insert/{}", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_insert_content(&resolved, &payload.target, &payload.content).await {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// 見出し更新ハンドラー
async fn update_headline_handler(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<UpdateHeadlineRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/edit/headline/update/{}", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_update_headline(
        &resolved,
        &payload.target,
        &payload.new_title,
        &payload.new_body,
    )
    .await
    {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// 見出し削除ハンドラー
async fn delete_headline_handler(
    State(state): State<AppState>,
    Path(filepath): Path<String>,
    AxumJson(payload): AxumJson<DeleteHeadlineRequest>,
) -> ApiResult<AxumJson<WriteResponse>> {
    debug!("POST /api/edit/headline/delete/{}", filepath);
    let resolved = state.file_resolver.resolve_file(&filepath).await?;

    match crate::edit::do_delete_headline(&resolved, &payload.target).await {
        Ok(msg) => Ok(AxumJson(WriteResponse {
            success: true,
            message: msg,
        })),
        Err(e) => Err(e.into()),
    }
}

/// クエリパラメータの検証
fn validate_query_parameters(query: &OrgFileQuery) -> ApiResult<()> {
    // max_depthの範囲チェック
    if query.max_depth == 0 || query.max_depth > 100 {
        return Err(ApiError::InvalidQueryParameter {
            parameter: "max_depth".to_string(),
            value: query.max_depth.to_string(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use serde_json::Value;
    use tempfile::TempDir;
    use tokio::fs;
    use tower::ServiceExt;

    fn create_test_config(org_paths: Vec<String>) -> Config {
        Config {
            org_path: org_paths,
            server_port: 3000,
            server_host: "127.0.0.1".to_string(),
            mcp_host: "127.0.0.1".to_string(),
            mcp_port: 3001,
            mcp_allowed_hosts: vec![],
            mcp_allowed_origins: vec![],
        }
    }

    async fn create_test_app(config: Config) -> Router {
        let file_resolver = Arc::new(FileResolver::new(&config));
        let app_state = AppState { file_resolver };

        Router::new()
            .route("/", get(root))
            .route("/api/orgs/{*filepath}", get(get_org_file))
            .route("/api/edit/todo/{*filepath}", post(update_todo_status))
            .route("/api/edit/append/{*filepath}", post(append_task))
            .route("/api/edit/schedule/{*filepath}", post(update_scheduling))
            .route(
                "/api/edit/headline/insert/{*filepath}",
                post(insert_content_handler),
            )
            .route(
                "/api/edit/headline/update/{*filepath}",
                post(update_headline_handler),
            )
            .route(
                "/api/edit/headline/delete/{*filepath}",
                post(delete_headline_handler),
            )
            .with_state(app_state)
    }

    #[tokio::test]
    async fn test_root_endpoint() {
        let config = create_test_config(vec![]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_get_org_file_success() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();

        // テストファイルを作成
        let test_content = r#"#+TITLE: Test Document
#+AUTHOR: Test Author

* First Section
This is the first section.

** Subsection
This is a subsection.
"#;
        let test_file_path = temp_dir.path().join("test.org");
        fs::write(&test_file_path, test_content).await?;

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/orgs/test.org")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
        let json: Value = serde_json::from_slice(&body)?;

        // JSONの基本構造を確認
        assert!(json.get("title").is_some());
        assert!(json.get("sections").is_some());

        Ok(())
    }

    #[tokio::test]
    async fn test_get_org_file_not_found() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/orgs/nonexistent.org")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        Ok(())
    }

    #[tokio::test]
    async fn test_get_org_file_with_query_params() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();

        // テストファイルを作成
        let test_file_path = temp_dir.path().join("test.org");
        fs::write(&test_file_path, "* Test").await?;

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/orgs/test.org?pretty=true&max_depth=5")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        Ok(())
    }

    #[tokio::test]
    async fn test_get_org_file_invalid_extension() -> Result<()> {
        let config = create_test_config(vec!["/tmp".to_string()]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/orgs/test.txt")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    }

    #[tokio::test]
    async fn test_get_org_file_path_traversal() -> Result<()> {
        let config = create_test_config(vec!["/tmp".to_string()]);
        let app = create_test_app(config).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/orgs/../etc/passwd.org")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    }

    #[tokio::test]
    async fn test_query_parameter_validation() {
        let query = OrgFileQuery {
            pretty: true,
            include_position: false,
            include_empty_sections: true,
            max_depth: 5,
        };
        assert!(validate_query_parameters(&query).is_ok());

        // 無効なmax_depth
        let query = OrgFileQuery {
            pretty: true,
            include_position: false,
            include_empty_sections: true,
            max_depth: 0,
        };
        assert!(validate_query_parameters(&query).is_err());

        let query = OrgFileQuery {
            pretty: true,
            include_position: false,
            include_empty_sections: true,
            max_depth: 101,
        };
        assert!(validate_query_parameters(&query).is_err());
    }

    #[tokio::test]
    async fn ambiguous_files_and_targets_cannot_change_a_headline() -> Result<()> {
        let first = TempDir::new()?;
        let second = TempDir::new()?;
        let input = "* TODO Task\n* TODO Task\n";
        for root in [&first, &second] {
            fs::write(root.path().join("shared.org"), input).await?;
        }
        fs::write(first.path().join("unique.org"), input).await?;
        let roots = [&first, &second].map(|dir| dir.path().display().to_string());
        let app = create_test_app(create_test_config(roots.into())).await;
        for (file, target, status, error_code) in [
            (
                "shared.org",
                serde_json::json!({"line_number": 1}),
                StatusCode::CONFLICT,
                Some("AMBIGUOUS_FILE"),
            ),
            (
                "unique.org",
                serde_json::json!({"path": ["Task"]}),
                StatusCode::CONFLICT,
                Some("AMBIGUOUS_TARGET"),
            ),
            (
                "unique.org",
                serde_json::json!({"line_number": 2, "expected_title":"Other"}),
                StatusCode::BAD_REQUEST,
                Some("INVALID_TARGET"),
            ),
            (
                "unique.org",
                serde_json::json!({"path": ["Task"], "line_number": 2}),
                StatusCode::UNPROCESSABLE_ENTITY,
                None,
            ),
            (
                "unique.org",
                serde_json::json!({"line_number": 2, "expected_titel": "Other"}),
                StatusCode::UNPROCESSABLE_ENTITY,
                None,
            ),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/edit/todo/{file}"))
                        .header("Content-Type", "application/json")
                        .body(Body::from(
                            serde_json::json!({"target": target, "new_status": "DONE"}).to_string(),
                        ))?,
                )
                .await?;
            assert_eq!(response.status(), status);
            if let Some(code) = error_code {
                let body = axum::body::to_bytes(response.into_body(), 4096).await?;
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body)?["error"],
                    code
                );
            }
        }
        for path in [
            first.path().join("shared.org"),
            second.path().join("shared.org"),
            first.path().join("unique.org"),
        ] {
            assert_eq!(fs::read_to_string(path).await?, input);
        }
        Ok(())
    }

    #[tokio::test]
    async fn test_update_todo_status_endpoint() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();
        let test_file_path = temp_dir.path().join("test_write.org");
        fs::write(&test_file_path, "* TODO Test Task\n").await?;

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let payload = UpdateTodoStatusRequest {
            target: crate::edit::TargetEntry::Line {
                line_number: 1,
                expected_title: None,
            },
            new_status: "DONE".to_string(),
        };

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/edit/todo/test_write.org")
                    .header("Content-Type", "application/json")
                    .body(Body::from(serde_json::to_string(&payload)?))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let content = fs::read_to_string(&test_file_path).await?;
        assert_eq!(content, "* DONE Test Task\n");
        Ok(())
    }

    #[tokio::test]
    async fn invalid_headline_fields_leave_file_unchanged() -> Result<()> {
        let dir = TempDir::new()?;
        let path = dir.path().join("tasks.org");
        fs::write(&path, "* Task\n").await?;
        let app = create_test_app(create_test_config(vec![dir.path().display().to_string()])).await;
        for (route, payload) in [
            ("append", serde_json::json!({"title":"One\n* Two"})),
            (
                "todo",
                serde_json::json!({"target":{"line_number":1},"new_status":"BLOCKED"}),
            ),
            (
                "headline/update",
                serde_json::json!({"target":{"line_number":1},"new_title":"DONE Review","new_body":""}),
            ),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/edit/{route}/tasks.org"))
                        .header("Content-Type", "application/json")
                        .body(Body::from(payload.to_string()))?,
                )
                .await?;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let body = axum::body::to_bytes(response.into_body(), 4096).await?;
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body)?["error"],
                "INVALID_TARGET"
            );
            assert_eq!(fs::read_to_string(&path).await?, "* Task\n");
        }
        Ok(())
    }

    #[tokio::test]
    async fn test_append_task_endpoint() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();
        let test_file_path = temp_dir.path().join("test_append.org");
        fs::write(&test_file_path, "* Existing Task\n").await?;

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let payload = AppendTaskRequest {
            title: "New Task".to_string(),
            status: Some("TODO".to_string()),
            tags: Some(vec!["work".to_string()]),
        };

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/edit/append/test_append.org")
                    .header("Content-Type", "application/json")
                    .body(Body::from(serde_json::to_string(&payload)?))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let content = fs::read_to_string(&test_file_path).await?;
        assert!(content.contains("* TODO New Task :work:"));
        Ok(())
    }

    #[tokio::test]
    async fn test_update_scheduling_endpoint() -> Result<()> {
        let temp_dir = TempDir::new()?;
        let temp_path = temp_dir.path().to_string_lossy().to_string();
        let test_file_path = temp_dir.path().join("test_schedule.org");
        fs::write(&test_file_path, "* Task Setup\n").await?;

        let config = create_test_config(vec![temp_path]);
        let app = create_test_app(config).await;

        let payload = UpdateSchedulingRequest {
            target: crate::edit::TargetEntry::Line {
                line_number: 1,
                expected_title: None,
            },
            scheduling_type: "SCHEDULED".to_string(),
            timestamp: "<2026-03-01 Sun>".to_string(),
        };

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/edit/schedule/test_schedule.org")
                    .header("Content-Type", "application/json")
                    .body(Body::from(serde_json::to_string(&payload)?))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let content = fs::read_to_string(&test_file_path).await?;
        assert!(content.contains("SCHEDULED: <2026-03-01 Sun>"));
        Ok(())
    }
}
