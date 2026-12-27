#![allow(clippy::result_large_err)]
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{watch, Mutex};

use super::client::NodejsCaller;

pub const TASK_SPACE_NAME: &str = "xianyu-mcp";
pub const EGO_RESULT_MARKER: &str = "__XIANYU_MCP_EGO_RESULT__";
const FINISH_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone)]
pub struct BrowserExecutionError {
    pub message: String,
    pub space_id: Option<Value>,
    pub output: String,
    pub script: Option<String>,
    pub remote_name: Option<String>,
    pub remote_stack: Option<String>,
}
impl std::fmt::Display for BrowserExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for BrowserExecutionError {}

#[derive(Debug, Clone)]
pub struct EgoErrorPayload {
    pub name: Option<String>,
    pub message: String,
    pub stack: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EgoExecutionPayload {
    pub space_id: Option<Value>,
    pub result: Option<Value>,
    pub error: Option<EgoErrorPayload>,
}

#[async_trait]
pub trait BrowserExecutor: Send + Sync {
    async fn execute(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
        lane: &str,
    ) -> Result<Value, BrowserExecutionError>;
    async fn check_health(&self) -> Result<(), BrowserExecutionError>;
}

struct SessionState {
    space_id: Option<Value>,
    closed: bool,
    in_flight: usize,
}

pub struct BrowserSession {
    caller: Arc<dyn NodejsCaller>,
    state: Mutex<SessionState>,
    first_run: Mutex<()>,
    lanes: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    idle_tx: watch::Sender<usize>,
    close_lock: Mutex<()>,
}

impl BrowserSession {
    pub fn new(caller: Arc<dyn NodejsCaller>) -> Self {
        let (idle_tx, _idle_rx) = watch::channel(0usize);
        Self {
            caller,
            state: Mutex::new(SessionState {
                space_id: None,
                closed: false,
                in_flight: 0,
            }),
            first_run: Mutex::new(()),
            lanes: std::sync::Mutex::new(HashMap::new()),
            idle_tx,
            close_lock: Mutex::new(()),
        }
    }

    pub async fn execute(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
        lane: &str,
    ) -> Result<Value, BrowserExecutionError> {
        if script.trim().is_empty() {
            return Err(BrowserExecutionError {
                message: "Browser script must not be empty".to_string(),
                space_id: None,
                output: String::new(),
                script: Some(script.to_string()),
                remote_name: None,
                remote_stack: None,
            });
        }
        {
            let mut state = self.state.lock().await;
            if state.closed {
                return Err(closed_error(state.space_id.clone(), Some(script)));
            }
            state.in_flight += 1;
            let _ = self.idle_tx.send(state.in_flight);
        }

        let lane_lock = {
            let mut lanes = self.lanes.lock().unwrap_or_else(|err| err.into_inner());
            lanes
                .entry(lane.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let result = {
            let _lane_guard = lane_lock.lock().await;
            self.run(script, timeout_ms).await
        };

        {
            let mut state = self.state.lock().await;
            state.in_flight = state.in_flight.saturating_sub(1);
            let _ = self.idle_tx.send(state.in_flight);
        }
        result
    }

    async fn run(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<Value, BrowserExecutionError> {
        {
            let state = self.state.lock().await;
            if state.closed {
                return Err(closed_error(state.space_id.clone(), Some(script)));
            }
        }

        let needs_first_run = self.state.lock().await.space_id.is_none();
        if needs_first_run {
            let _first_guard = self.first_run.lock().await;
            let still_unset = self.state.lock().await.space_id.is_none();
            if still_unset {
                return self.invoke(script, timeout_ms).await;
            }
        }
        self.invoke(script, timeout_ms).await
    }

    async fn invoke(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
    ) -> Result<Value, BrowserExecutionError> {
        let saved_id = self.state.lock().await.space_id.clone();
        let wrapped = build_execute_script(script, saved_id.as_ref());
        let output = match self.caller.call_nodejs(&wrapped, timeout_ms).await {
            Ok(output) => output,
            Err(error) => {
                let diagnostic_output = error.output.clone().unwrap_or_default();
                if let Some(payload) = try_parse_payload(&diagnostic_output) {
                    if payload.error.is_some() {
                        return Err(create_remote_error(&payload, &diagnostic_output, script));
                    }
                }
                let space_id = self.state.lock().await.space_id.clone();
                return Err(BrowserExecutionError {
                    message: format!("ego-bridge nodejs call failed: {}", error.message),
                    space_id,
                    output: diagnostic_output,
                    script: Some(script.to_string()),
                    remote_name: None,
                    remote_stack: None,
                });
            }
        };

        let payload = match parse_ego_execution_output(&output) {
            Ok(payload) => payload,
            Err(error) => {
                let space_id = self.state.lock().await.space_id.clone();
                return Err(BrowserExecutionError {
                    message: error.message,
                    space_id,
                    output,
                    script: Some(script.to_string()),
                    remote_name: None,
                    remote_stack: None,
                });
            }
        };

        if let Some(space_id) = payload.space_id.clone() {
            self.state.lock().await.space_id = Some(space_id);
        }
        if payload.error.is_some() {
            return Err(create_remote_error(&payload, &output, script));
        }
        Ok(payload.result.unwrap_or(Value::Null))
    }

    pub async fn check_health(&self) -> Result<(), BrowserExecutionError> {
        let space_id = {
            let state = self.state.lock().await;
            if state.closed {
                return Err(closed_error(state.space_id.clone(), None::<&str>));
            }
            state.space_id.clone()
        };
        self.caller
            .check_health()
            .await
            .map_err(|error| BrowserExecutionError {
                message: error.message,
                space_id,
                output: error.output.unwrap_or_default(),
                script: None,
                remote_name: None,
                remote_stack: None,
            })
    }

    pub async fn close(&self) {
        let _close_guard = self.close_lock.lock().await;
        {
            let mut state = self.state.lock().await;
            if state.closed {
                return;
            }
            state.closed = true;
        }

        let mut idle = self.idle_tx.subscribe();
        let _ = idle.wait_for(|count| *count == 0).await;

        let space_id = self.state.lock().await.space_id.clone();
        if let Some(space_id) = space_id {
            let _ = self
                .caller
                .call_nodejs(&build_finish_script(&space_id), Some(FINISH_TIMEOUT_MS))
                .await;
        }
        let _ = self.caller.close().await;
    }
}

#[async_trait]
impl BrowserExecutor for BrowserSession {
    async fn execute(
        &self,
        script: &str,
        timeout_ms: Option<u64>,
        lane: &str,
    ) -> Result<Value, BrowserExecutionError> {
        BrowserSession::execute(self, script, timeout_ms, lane).await
    }

    async fn check_health(&self) -> Result<(), BrowserExecutionError> {
        BrowserSession::check_health(self).await
    }
}

fn closed_error(space_id: Option<Value>, script: Option<&str>) -> BrowserExecutionError {
    BrowserExecutionError {
        message: "BrowserSession is closed".to_string(),
        space_id,
        output: String::new(),
        script: script.map(|value| value.to_string()),
        remote_name: None,
        remote_stack: None,
    }
}

pub fn parse_ego_execution_output(
    output: &str,
) -> Result<EgoExecutionPayload, BrowserExecutionError> {
    let lines: Vec<&str> = output.split('\n').collect();
    for line in lines.iter().rev() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some(marker_index) = line.rfind(EGO_RESULT_MARKER) else {
            continue;
        };
        let json = line[marker_index + EGO_RESULT_MARKER.len()..].trim();
        if json.is_empty() {
            continue;
        }
        let Ok(candidate) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        if let Some(payload) = parse_payload_value(&candidate) {
            return Ok(payload);
        }
    }

    Err(BrowserExecutionError {
        message: "ego-bridge output did not contain a valid result marker".to_string(),
        space_id: None,
        output: output.to_string(),
        script: None,
        remote_name: None,
        remote_stack: None,
    })
}

fn parse_payload_value(value: &Value) -> Option<EgoExecutionPayload> {
    let object = value.as_object()?;
    let space_id = match object.get("spaceId")? {
        Value::Null => None,
        Value::String(text) => Some(Value::String(text.clone())),
        Value::Number(number) => Some(Value::Number(number.clone())),
        _ => return None,
    };
    let error = match object.get("error") {
        None => None,
        Some(error_value) => {
            let error_object = error_value.as_object()?;
            let message = error_object.get("message")?.as_str()?.to_string();
            Some(EgoErrorPayload {
                name: error_object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(String::from),
                message,
                stack: error_object
                    .get("stack")
                    .and_then(Value::as_str)
                    .map(String::from),
            })
        }
    };
    Some(EgoExecutionPayload {
        space_id,
        result: object.get("result").cloned(),
        error,
    })
}

fn try_parse_payload(output: &str) -> Option<EgoExecutionPayload> {
    if output.is_empty() {
        return None;
    }
    parse_ego_execution_output(output).ok()
}

fn create_remote_error(
    payload: &EgoExecutionPayload,
    output: &str,
    script: &str,
) -> BrowserExecutionError {
    let error = payload.error.as_ref();
    let remote_message = error
        .map(|error| error.message.clone())
        .unwrap_or_else(|| "unknown browser script error".to_string());
    BrowserExecutionError {
        message: format!("Browser script failed: {}", remote_message),
        space_id: payload.space_id.clone(),
        output: output.to_string(),
        script: Some(script.to_string()),
        remote_name: error.and_then(|error| error.name.clone()),
        remote_stack: error.and_then(|error| error.stack.clone()),
    }
}

fn build_execute_script(body: &str, saved_id: Option<&Value>) -> String {
    let marker = serde_json::to_string(EGO_RESULT_MARKER).unwrap_or_else(|_| "\"\"".to_string());
    let space_name = serde_json::to_string(TASK_SPACE_NAME).unwrap_or_else(|_| "\"\"".to_string());
    let saved = match saved_id {
        Some(value) => serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    };
    let script = EXECUTE_TEMPLATE
        .replace("__XIANYU_TEMPLATE_MARKER__", &marker)
        .replace("__XIANYU_TEMPLATE_SPACE_NAME__", &space_name)
        .replace("__XIANYU_TEMPLATE_SAVED_ID__", &saved);
    script.replace("__XIANYU_TEMPLATE_BODY__", body)
}

fn build_finish_script(space_id: &Value) -> String {
    let marker = serde_json::to_string(EGO_RESULT_MARKER).unwrap_or_else(|_| "\"\"".to_string());
    let saved = serde_json::to_string(space_id).unwrap_or_else(|_| "null".to_string());
    FINISH_TEMPLATE
        .replace("__XIANYU_TEMPLATE_MARKER__", &marker)
        .replace("__XIANYU_TEMPLATE_SPACE_ID__", &saved)
}

const EXECUTE_TEMPLATE: &str = r#"(async () => {
  const __xianyuMarker = __XIANYU_TEMPLATE_MARKER__;
  const __xianyuSpaceName = __XIANYU_TEMPLATE_SPACE_NAME__;
  const __xianyuSavedId = __XIANYU_TEMPLATE_SAVED_ID__;

  async function __xianyuEnsurePages(task) {
    const pages = await task.pages();
    const labels = new Set(pages.map((page) => page.label));
    const unlabelled = (await task.tabs()).filter((tab) => !tab.label);
    for (const label of ["p1", "p2"]) {
      if (labels.has(label)) {
        continue;
      }
      const tab = unlabelled.shift();
      if (tab) {
        const page = await task.adopt(tab.page, { as: label });
        labels.add(page.label);
      } else {
        const page = await task.newPage();
        labels.add(page.label);
      }
    }
  }

  function __xianyuDescribeError(error) {
    if (error && typeof error === "object") {
      return {
        name: typeof error.name === "string" ? error.name : "Error",
        message: typeof error.message === "string" ? error.message : String(error),
        stack: typeof error.stack === "string" ? error.stack : undefined,
      };
    }
    return { name: "Error", message: String(error) };
  }

  let __xianyuSpaceId = null;
  try {
    const spaces = await listTaskSpaces();
    let entry = __xianyuSavedId === null
      ? undefined
      : spaces.find((space) => space.id === __xianyuSavedId);
    if (entry === undefined) {
      entry = spaces.find((space) => space.name === __xianyuSpaceName);
    }

    let task;
    if (entry === undefined) {
      task = await taskSpace(__xianyuSpaceName);
    } else if (entry.ownership === "user") {
      task = await claimTaskSpace(entry.id);
    } else if (entry.ownership === "agentDelegatedToUser") {
      task = await takeOverTaskSpace(entry.id);
    } else {
      task = await taskSpace(entry.id);
    }

    __xianyuSpaceId = task.spaceId;
    await __xianyuEnsurePages(task);

    const getPage = async (label) => {
      const pages = await task.pages();
      const existing = pages.find((page) => page.label === label);
      if (existing) {
        return existing;
      }
      const tab = (await task.tabs()).find((item) => !item.label);
      if (tab) {
        return task.adopt(tab.page, { as: label });
      }
      return task.newPage();
    };

    const result = await (async () => {
__XIANYU_TEMPLATE_BODY__
    })();

    console.log(__xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, result }));
  } catch (error) {
    console.log(
      __xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, error: __xianyuDescribeError(error) }),
    );
  }
})();"#;

const FINISH_TEMPLATE: &str = r#"(async () => {
  const __xianyuMarker = __XIANYU_TEMPLATE_MARKER__;
  const __xianyuSpaceId = __XIANYU_TEMPLATE_SPACE_ID__;

  function __xianyuDescribeError(error) {
    if (error && typeof error === "object") {
      return {
        name: typeof error.name === "string" ? error.name : "Error",
        message: typeof error.message === "string" ? error.message : String(error),
        stack: typeof error.stack === "string" ? error.stack : undefined,
      };
    }
    return { name: "Error", message: String(error) };
  }

  try {
    const spaces = await listTaskSpaces();
    const entry = spaces.find((space) => space.id === __xianyuSpaceId);
    if (entry === undefined) {
      console.log(__xianyuMarker + JSON.stringify({ spaceId: __xianyuSpaceId, result: false }));
      return;
    }

    let task;
    if (entry.ownership === "user") {
      task = await claimTaskSpace(entry.id);
    } else if (entry.ownership === "agentDelegatedToUser") {
      task = await takeOverTaskSpace(entry.id);
    } else {
      task = await taskSpace(entry.id);
    }

    await task.finish({ keep: [] });
    console.log(__xianyuMarker + JSON.stringify({ spaceId: task.spaceId, result: true }));
  } catch (error) {
    console.log(
      __xianyuMarker + JSON.stringify({ spaceId: null, error: __xianyuDescribeError(error) }),
    );
  }
})();"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ego::client::EgoClientError;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeCaller {
        active: AtomicUsize,
        max_active: AtomicUsize,
        calls: std::sync::Mutex<Vec<(String, Option<u64>)>>,
        finish_calls: std::sync::Mutex<Vec<(String, Option<u64>)>>,
        close_count: AtomicUsize,
    }

    impl FakeCaller {
        fn new() -> Self {
            Self {
                active: AtomicUsize::new(0),
                max_active: AtomicUsize::new(0),
                calls: std::sync::Mutex::new(Vec::new()),
                finish_calls: std::sync::Mutex::new(Vec::new()),
                close_count: AtomicUsize::new(0),
            }
        }

        fn scripts(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .map(|(script, _)| script.clone())
                .collect()
        }
    }

    fn extract_value(script: &str) -> Option<String> {
        let re = regex::Regex::new(r#"return "([^"]+)";"#).unwrap();
        re.captures(script).map(|captures| captures[1].to_string())
    }

    #[async_trait]
    impl NodejsCaller for FakeCaller {
        async fn call_nodejs(
            &self,
            script: &str,
            timeout_ms: Option<u64>,
        ) -> Result<String, EgoClientError> {
            if script.contains("task.finish(") {
                self.finish_calls
                    .lock()
                    .unwrap()
                    .push((script.to_string(), timeout_ms));
                return Ok(format!(
                    "{}{}",
                    EGO_RESULT_MARKER,
                    json!({ "spaceId": 1, "result": true })
                ));
            }

            self.calls
                .lock()
                .unwrap()
                .push((script.to_string(), timeout_ms));
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(active, Ordering::SeqCst);
            let value = extract_value(script);
            let delay = if value.as_deref() == Some("slow") {
                30
            } else {
                10
            };
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);

            match value.as_deref() {
                Some("remote-error") => Err(EgoClientError {
                    message: format!(
                        "MCP tool \"nodejs\" failed: {}{}",
                        EGO_RESULT_MARKER,
                        json!({
                            "spaceId": null,
                            "error": {
                                "name": "TypeError",
                                "message": "remote boom",
                                "stack": "TypeError: remote boom"
                            }
                        })
                    ),
                    tool: Some("nodejs".to_string()),
                    output: Some(format!(
                        "{}{}",
                        EGO_RESULT_MARKER,
                        json!({
                            "spaceId": null,
                            "error": {
                                "name": "TypeError",
                                "message": "remote boom",
                                "stack": "TypeError: remote boom"
                            }
                        })
                    )),
                }),
                Some("node-fail") => Err(EgoClientError {
                    message: "socket closed".to_string(),
                    tool: None,
                    output: None,
                }),
                Some("script-error") => Ok(format!(
                    "{}{}",
                    EGO_RESULT_MARKER,
                    json!({
                        "spaceId": 1,
                        "error": {
                            "name": "Error",
                            "message": "boom",
                            "stack": "Error: boom"
                        }
                    })
                )),
                other => Ok(format!(
                    "{}{}",
                    EGO_RESULT_MARKER,
                    json!({ "spaceId": 1, "result": other.unwrap_or("true") })
                )),
            }
        }

        async fn check_health(&self) -> Result<(), EgoClientError> {
            Ok(())
        }

        async fn close(&self) -> Result<(), EgoClientError> {
            self.close_count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn parses_the_result_marker_from_stderr_wrapped_mcp_output() {
        let output = format!(
            "[stderr]\n{}{{\"spaceId\":7,\"result\":{{\"label\":\"p1\"}}}}\r\n\r\n",
            EGO_RESULT_MARKER
        );

        let payload = parse_ego_execution_output(&output).unwrap();

        assert_eq!(payload.space_id, Some(json!(7)));
        assert_eq!(payload.result, Some(json!({ "label": "p1" })));
        assert!(payload.error.is_none());
    }

    #[test]
    fn accepts_a_missing_result_key() {
        let payload = parse_ego_execution_output(&format!(
            "{}{{\"spaceId\":\"space-1\"}}",
            EGO_RESULT_MARKER
        ))
        .unwrap();

        assert_eq!(payload.space_id, Some(json!("space-1")));
        assert_eq!(payload.result, None);
    }

    #[test]
    fn parses_an_error_marker_even_without_a_resolved_space_id() {
        let output = format!(
            "noise\n{}{{\"spaceId\":null,\"error\":{{\"name\":\"Error\",\"message\":\"boom\",\"stack\":\"Error: boom\"}}}}",
            EGO_RESULT_MARKER
        );

        let payload = parse_ego_execution_output(&output).unwrap();

        assert_eq!(payload.space_id, None);
        let error = payload.error.unwrap();
        assert_eq!(error.message, "boom");
        assert_eq!(error.stack.as_deref(), Some("Error: boom"));
        assert_eq!(error.name.as_deref(), Some("Error"));
    }

    #[test]
    fn uses_the_last_valid_marker_when_earlier_output_contains_marker_like_text() {
        let output = [
            format!("{}{{not json}}", EGO_RESULT_MARKER),
            format!(
                "page text mentioning {} but not a payload",
                EGO_RESULT_MARKER
            ),
            format!("{}{{\"spaceId\":3,\"result\":42}}", EGO_RESULT_MARKER),
        ]
        .join("\n");

        let payload = parse_ego_execution_output(&output).unwrap();

        assert_eq!(payload.space_id, Some(json!(3)));
        assert_eq!(payload.result, Some(json!(42)));
    }

    #[test]
    fn rejects_output_without_a_marker() {
        let error = parse_ego_execution_output("[stderr]\nplain output").unwrap_err();
        assert!(error.message.contains("result marker"));
        assert_eq!(error.output, "[stderr]\nplain output");
    }

    #[test]
    fn rejects_a_marker_followed_by_invalid_json() {
        let error = parse_ego_execution_output(&format!("{}{{\"spaceId\":", EGO_RESULT_MARKER))
            .unwrap_err();
        assert!(error.message.contains("result marker"));
    }

    #[tokio::test]
    async fn serializes_work_assigned_to_the_same_page_lane() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());
        session
            .execute("return \"warmup\";", Some(1000), "warmup")
            .await
            .unwrap();
        caller.max_active.store(0, Ordering::SeqCst);

        let (first, second) = tokio::join!(
            session.execute("return \"slow\";", Some(1000), "p2"),
            session.execute("return \"fast\";", Some(1000), "p2"),
        );

        assert_eq!(first.unwrap(), json!("slow"));
        assert_eq!(second.unwrap(), json!("fast"));
        assert_eq!(caller.max_active.load(Ordering::SeqCst), 1);
        session.close().await;
    }

    #[tokio::test]
    async fn runs_independent_page_lanes_concurrently() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());
        session
            .execute("return \"warmup\";", Some(1000), "warmup")
            .await
            .unwrap();
        caller.max_active.store(0, Ordering::SeqCst);

        let (search, chat) = tokio::join!(
            session.execute("return \"search\";", Some(1000), "p1"),
            session.execute("return \"chat\";", Some(1000), "p2"),
        );

        assert_eq!(search.unwrap(), json!("search"));
        assert_eq!(chat.unwrap(), json!("chat"));
        assert_eq!(caller.max_active.load(Ordering::SeqCst), 2);
        session.close().await;
    }

    #[tokio::test]
    async fn queue_errors_do_not_poison_later_tasks() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());
        session
            .execute("return \"warmup\";", Some(1000), "warmup")
            .await
            .unwrap();

        let (failed, succeeded) = tokio::join!(
            session.execute("return \"script-error\";", Some(1000), "p2"),
            session.execute("return \"fast\";", Some(1000), "p2"),
        );

        let error = failed.unwrap_err();
        assert_eq!(error.message, "Browser script failed: boom");
        assert_eq!(error.remote_name.as_deref(), Some("Error"));
        assert_eq!(error.remote_stack.as_deref(), Some("Error: boom"));
        assert_eq!(error.space_id, Some(json!(1)));
        assert!(error.output.contains("__XIANYU_MCP_EGO_RESULT__"));
        assert_eq!(succeeded.unwrap(), json!("fast"));
        session.close().await;
    }

    #[tokio::test]
    async fn remote_error_marker_is_extracted_from_error_output() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());

        let error = session
            .execute("return \"remote-error\";", Some(1000), "p1")
            .await
            .unwrap_err();

        assert_eq!(error.message, "Browser script failed: remote boom");
        assert_eq!(error.remote_name.as_deref(), Some("TypeError"));
        assert_eq!(
            error.remote_stack.as_deref(),
            Some("TypeError: remote boom")
        );
        assert_eq!(error.space_id, None);
        assert!(error.output.contains("__XIANYU_MCP_EGO_RESULT__"));
        assert_eq!(error.script.as_deref(), Some("return \"remote-error\";"));
        session.close().await;
    }

    #[tokio::test]
    async fn nodejs_transport_failure_without_marker_is_reported() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());

        let error = session
            .execute("return \"node-fail\";", None, "p1")
            .await
            .unwrap_err();

        assert_eq!(
            error.message,
            "ego-bridge nodejs call failed: socket closed"
        );
        assert_eq!(error.output, "");
        session.close().await;
    }

    #[tokio::test]
    async fn rejects_empty_scripts_and_calls_after_close() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());

        let empty = session.execute("   ", None, "p1").await.unwrap_err();
        assert_eq!(empty.message, "Browser script must not be empty");
        assert_eq!(empty.script.as_deref(), Some("   "));

        session
            .execute("return \"warmup\";", Some(1000), "p1")
            .await
            .unwrap();
        session.close().await;

        let closed = session
            .execute("return \"after\";", Some(1000), "p1")
            .await
            .unwrap_err();
        assert_eq!(closed.message, "BrowserSession is closed");

        let health = session.check_health().await.unwrap_err();
        assert_eq!(health.message, "BrowserSession is closed");
    }

    #[tokio::test]
    async fn close_finishes_the_space_once_and_is_idempotent() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());
        session
            .execute("return \"warmup\";", Some(1000), "p1")
            .await
            .unwrap();

        session.close().await;
        session.close().await;

        let finish_calls = caller.finish_calls.lock().unwrap().clone();
        assert_eq!(finish_calls.len(), 1);
        let (script, timeout_ms) = &finish_calls[0];
        assert_eq!(*timeout_ms, Some(30_000));
        assert!(script.contains("task.finish({ keep: [] })"));
        assert!(script.contains("const __xianyuSpaceId = 1;"));
        assert_eq!(caller.close_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn concurrent_first_runs_establish_the_space_once() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());

        let (first, second) = tokio::join!(
            session.execute("return \"a\";", Some(1000), "p1"),
            session.execute("return \"b\";", Some(1000), "p2"),
        );

        assert_eq!(first.unwrap(), json!("a"));
        assert_eq!(second.unwrap(), json!("b"));
        let scripts = caller.scripts();
        assert_eq!(scripts.len(), 2);
        assert!(scripts
            .iter()
            .any(|script| script.contains("const __xianyuSavedId = null;")));
        assert!(scripts
            .iter()
            .any(|script| script.contains("const __xianyuSavedId = 1;")));
        session.close().await;
    }

    #[tokio::test]
    async fn execute_script_embeds_marker_and_body() {
        let caller = Arc::new(FakeCaller::new());
        let session = BrowserSession::new(caller.clone());
        session
            .execute("return \"hello\";", Some(1234), "p1")
            .await
            .unwrap();

        let calls = caller.calls.lock().unwrap().clone();
        let (script, timeout_ms) = &calls[0];
        assert_eq!(*timeout_ms, Some(1234));
        assert!(script.contains("const __xianyuMarker = \"__XIANYU_MCP_EGO_RESULT__\";"));
        assert!(script.contains("const __xianyuSpaceName = \"xianyu-mcp\";"));
        assert!(script.contains("const __xianyuSavedId = null;"));
        assert!(script.contains("return \"hello\";"));
        session.close().await;
    }
}
