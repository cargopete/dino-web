//! The whole reply path through the router, with a scripted model and a fake
//! Serper, so nothing leaves the machine.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use dancho_model::ModelError;
use dancho_model::ModelEventStream;
use dancho_model::ModelFuture;
use dancho_model::ModelSession;
use dancho_model::SessionState;
use dancho_protocol::ModelEvent;
use dancho_protocol::ModelProfile;
use dancho_protocol::ProviderKind;
use dancho_protocol::StopReason;
use dancho_protocol::ToolCall;
use dancho_protocol::ToolDefinition;
use dancho_protocol::TurnInput;
use http_body_util::BodyExt;
use serde_json::Value;
use serde_json::json;
use tower::ServiceExt;

use crate::api;
use crate::chat::Engine;
use crate::chat::SessionFactory;
use crate::db;
use crate::tools::Tools;
use crate::tools::search::Serper;

type Script = Vec<Vec<ModelEvent>>;

struct Scripted {
    profile: ModelProfile,
    turns: VecDeque<Vec<ModelEvent>>,
    inputs: Arc<Mutex<Vec<TurnInput>>>,
    restored: Arc<Mutex<Option<SessionState>>>,
}

impl ModelSession for Scripted {
    fn profile(&self) -> &ModelProfile {
        &self.profile
    }

    fn next(&mut self, input: TurnInput) -> ModelFuture<'_, ModelEventStream> {
        self.inputs.lock().unwrap().push(input);
        let events = self.turns.pop_front().expect("the script ran out");
        Box::pin(async move {
            let stream: ModelEventStream =
                Box::pin(futures_util::stream::iter(events.into_iter().map(Ok)));
            Ok(stream)
        })
    }

    fn export_state(&self) -> Result<SessionState, ModelError> {
        Ok(SessionState {
            provider: ProviderKind::Qwen,
            model_key: "scripted".into(),
            version: 1,
            payload: json!({ "turns": self.inputs.lock().unwrap().len() }),
        })
    }

    fn restore_state(&mut self, state: &SessionState) -> Result<(), ModelError> {
        *self.restored.lock().unwrap() = Some(state.clone());
        Ok(())
    }
}

struct Factory {
    scripts: Mutex<VecDeque<Script>>,
    inputs: Arc<Mutex<Vec<TurnInput>>>,
    restored: Arc<Mutex<Option<SessionState>>>,
    tools_offered: Mutex<Vec<String>>,
}

impl SessionFactory for Factory {
    fn create(
        &self,
        _system_prompt: String,
        tools: Vec<ToolDefinition>,
    ) -> Result<Box<dyn ModelSession>, ModelError> {
        *self.tools_offered.lock().unwrap() = tools.into_iter().map(|t| t.name).collect();
        Ok(Box::new(Scripted {
            profile: dancho_model::builtin_profile("qwen3.7-plus").unwrap(),
            turns: self.scripts.lock().unwrap().pop_front().unwrap().into(),
            inputs: self.inputs.clone(),
            restored: self.restored.clone(),
        }))
    }
}

async fn fake_serper(hits: Arc<AtomicUsize>) -> String {
    let app = Router::new().route(
        "/search",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                assert_eq!(headers["x-api-key"], "test-key");
                let body: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(body["q"], "sofia weather");
                axum::Json(json!({
                    "organic": [
                        { "title": "Sofia forecast", "link": "https://weather.example/sofia",
                          "snippet": "Sunny, 18C" }
                    ]
                }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/search")
}

fn temp_db() -> String {
    let path = std::env::temp_dir().join(format!("dancho-web-test-{}.sqlite", db::new_id()));
    path.to_string_lossy().into_owned()
}

async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn sse_events(body: &str) -> Vec<(String, Value)> {
    body.split("\n\n")
        .filter_map(|block| {
            let mut name = None;
            let mut data = None;
            for line in block.lines() {
                if let Some(rest) = line.strip_prefix("event:") {
                    name = Some(rest.trim().to_owned());
                } else if let Some(rest) = line.strip_prefix("data:") {
                    data = Some(serde_json::from_str(rest.trim()).unwrap());
                }
            }
            Some((name?, data?))
        })
        .collect()
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_reply_searches_streams_cites_and_is_saved() {
    let hits = Arc::new(AtomicUsize::new(0));
    let endpoint = fake_serper(hits.clone()).await;
    let search_turn = vec![
        ModelEvent::ToolCallCompleted {
            call: ToolCall {
                id: "call-1".into(),
                name: "web_search".into(),
                arguments: json!({ "query": "sofia weather" }),
            },
        },
        ModelEvent::Finished {
            reason: StopReason::ToolUse,
        },
    ];
    let answer_turn = vec![
        ModelEvent::TextDelta {
            text: "Sunny and 18C ".into(),
        },
        ModelEvent::TextDelta {
            text: "[1](https://weather.example/sofia).".into(),
        },
        ModelEvent::Finished {
            reason: StopReason::EndTurn,
        },
    ];
    let second_reply = vec![vec![
        ModelEvent::TextDelta {
            text: "You're welcome.".into(),
        },
        ModelEvent::Finished {
            reason: StopReason::EndTurn,
        },
    ]];
    let factory = Arc::new(Factory {
        scripts: Mutex::new(VecDeque::from([
            vec![search_turn, answer_turn],
            second_reply,
        ])),
        inputs: Arc::default(),
        restored: Arc::default(),
        tools_offered: Mutex::default(),
    });
    let pool = db::open(&temp_db()).await.unwrap();
    let tools = Tools::new(Some(Serper::with_endpoint("test-key".into(), endpoint)));
    let app = api::router(Engine::new(pool, tools, factory.clone()));

    let (status, body) = send(&app, "POST", "/api/chats", Some(json!({}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let chat: Value = serde_json::from_str(&body).unwrap();
    let id = chat["id"].as_str().unwrap();
    assert_eq!(chat["title"], "New chat");

    let uri = format!("/api/chats/{id}/messages");
    let (status, body) = send(
        &app,
        "POST",
        &uri,
        Some(json!({ "content": "Weather in Sofia today?" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let events = sse_events(&body);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "user",
            "tool",
            "tool_done",
            "sources",
            "text",
            "text",
            "title",
            "done"
        ]
    );
    assert_eq!(
        events[1].1,
        json!({ "id": "call-1", "name": "web_search",
                                     "input": { "query": "sofia weather" } })
    );
    assert_eq!(events[2].1["ok"], true);
    assert_eq!(
        events[3].1["sources"][0]["url"],
        "https://weather.example/sofia"
    );
    assert_eq!(events[6].1["title"], "Weather in Sofia today?");
    let done = &events[7].1;
    assert_eq!(done["role"], "assistant");
    assert_eq!(
        done["content"],
        "Sunny and 18C [1](https://weather.example/sofia)."
    );
    assert_eq!(done["sources"].as_array().unwrap().len(), 1);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        *factory.tools_offered.lock().unwrap(),
        ["web_search", "web_fetch"]
    );

    // The model saw the numbered result, not the raw Serper JSON.
    let inputs = factory.inputs.lock().unwrap().clone();
    let TurnInput::ToolResults { results } = &inputs[1] else {
        panic!("second input should be tool results: {inputs:?}");
    };
    assert!(results[0].output.content.starts_with("[1] Sofia forecast"));

    let (_, body) = send(&app, "GET", &format!("/api/chats/{id}"), None).await;
    let stored: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(stored["title"], "Weather in Sofia today?");
    assert_eq!(stored["messages"].as_array().unwrap().len(), 2);
    assert_eq!(
        stored["messages"][1]["sources"][0]["title"],
        "Sofia forecast"
    );

    // A second message continues from the saved model history.
    let (_, body) = send(&app, "POST", &uri, Some(json!({ "content": "Thanks" }))).await;
    let names: Vec<String> = sse_events(&body).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["user", "text", "done"], "no second title");
    let restored = factory
        .restored
        .lock()
        .unwrap()
        .clone()
        .expect("history restored");
    assert_eq!(restored.payload, json!({ "turns": 2 }));

    let (_, body) = send(&app, "GET", "/api/chats", None).await;
    assert_eq!(
        serde_json::from_str::<Value>(&body)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (status, _) = send(&app, "DELETE", &format!("/api/chats/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&app, "GET", &format!("/api/chats/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bad_requests_are_refused_before_the_model_runs() {
    let factory = Arc::new(Factory {
        scripts: Mutex::default(),
        inputs: Arc::default(),
        restored: Arc::default(),
        tools_offered: Mutex::default(),
    });
    let pool = db::open(&temp_db()).await.unwrap();
    let app = api::router(Engine::new(pool, Tools::new(None), factory.clone()));

    let (status, _) = send(
        &app,
        "POST",
        "/api/chats/nope/messages",
        Some(json!({"content": "hi"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, body) = send(&app, "POST", "/api/chats", Some(json!({}))).await;
    let id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, body) = send(
        &app,
        "POST",
        &format!("/api/chats/{id}/messages"),
        Some(json!({"content": "  "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.contains("empty"));

    let (status, _) = send(
        &app,
        "PATCH",
        &format!("/api/chats/{id}"),
        Some(json!({"title": "  Trip   plans "})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = send(&app, "GET", &format!("/api/chats/{id}"), None).await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["title"],
        "Trip plans"
    );
    assert!(factory.inputs.lock().unwrap().is_empty());
}
