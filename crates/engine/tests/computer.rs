//! Schema revision 22 engine gate: the `/v1/computer/*` routes over a real socket and the real
//! `codedond` binary, against the deterministic fake driver (`CODEDON_COMPUTER_DRIVER=fake`).
//!
//! The fake driver is the point: every safety rule (password manager, elevated, stale snapshot,
//! consent, system shortcuts, key vocabulary) and every receipt/audit field is exercised without a
//! desktop, while the real native driver is proven separately by `crates/computer`'s real-window
//! smoke. What only the mounted engine can prove is asserted here: the auth/contract guards still
//! apply, the engine re-checks the policy before the driver, the action log is durable, and the typed
//! error envelope carries the refusal code.

mod support;

use codedon_api::{ErrorCode, ROUTES};
use codedond::client::{HttpRequest, HttpResponse};
use codedond::token::SecretToken;
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

const FAKE_WINDOW: i64 = 9001;
const FAKE_PASSWORD_MANAGER: i64 = 9002;
const FAKE_ELEVATED: i64 = 9003;

struct Fixture {
    engine: EngineProcess,
    token: SecretToken,
}

impl Fixture {
    fn start() -> Self {
        Self::start_with(&[("CODEDON_COMPUTER_DRIVER", "fake")])
    }

    fn start_with(env: &[(&str, &str)]) -> Self {
        let data = TestDataDir::new();
        let engine = EngineProcess::spawn(data, env, false);
        let token = engine.token();
        Self { engine, token }
    }

    fn api(&self, request: HttpRequest) -> HttpResponse {
        send_request(self.engine.port(), &authenticated(&self.token, request))
    }

    fn get(&self, path: &str) -> HttpResponse {
        self.api(HttpRequest::get(path))
    }

    fn post(&self, path: &str, body: &Value) -> HttpResponse {
        self.api(
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("body")),
        )
    }

    fn snapshot(&self, window: i64) -> Value {
        let response = self.post(
            "/v1/computer/tree",
            &json!({"window": window, "max_depth": 8, "max_nodes": 200}),
        );
        assert_eq!(response.status, 200, "tree: {}", response.text());
        response.json().expect("tree body")
    }

    fn find_node<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
        if node["id"] == id {
            return Some(node);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| Self::find_node(child, id))
    }
}

fn error_code(response: &HttpResponse) -> String {
    response
        .api_error()
        .expect("error envelope")
        .code()
        .to_string()
}

#[test]
fn the_status_publishes_the_driver_and_the_policy_and_guards_hold() {
    let fixture = Fixture::start();
    let response = fixture.get("/v1/computer/status");
    assert_eq!(response.status, 200, "{}", response.text());
    let status: Value = response.json().expect("status");
    assert_eq!(status["capabilities"]["driver"], "fake");
    assert_eq!(status["capabilities"]["available"], true);
    assert_eq!(status["capabilities"]["requires_consent"], true);
    assert_eq!(status["safety"]["consent_per_call"], true);
    assert_eq!(
        status["safety"]["tiers"].as_array().expect("tiers").len(),
        3
    );
    assert!(
        status["safety"]["password_managers"]
            .as_array()
            .expect("password managers")
            .iter()
            .any(|name| name == "keepass")
    );
    assert!(
        status["safety"]["blocked_shortcuts"]
            .as_array()
            .expect("shortcuts")
            .iter()
            .any(|shortcut| shortcut == "alt+f4")
    );
    assert_eq!(status["audit_log"], "computer-audit.jsonl");

    // The bearer/contract guards are the engine's existing middleware, not a bypass.
    let unauthenticated = send_request(
        fixture.engine.port(),
        &HttpRequest::get("/v1/computer/status"),
    );
    assert_eq!(unauthenticated.status, 401);
    let wrong_contract = send_request(
        fixture.engine.port(),
        &HttpRequest::get("/v1/computer/status")
            .with_header(
                "Authorization",
                format!("Bearer {}", fixture.token.to_hex()),
            )
            .with_header("X-Codedon-Contract", "v2"),
    );
    assert_eq!(wrong_contract.status, 426);
}

#[test]
fn the_window_and_app_inventory_lists_targets_with_their_safety_flags() {
    let fixture = Fixture::start();
    let windows: Value = fixture.get("/v1/computer/windows").json().expect("windows");
    let windows = windows["windows"].as_array().expect("array");
    assert!(windows.len() >= 4);
    let fake = windows
        .iter()
        .find(|window| window["window_id"] == FAKE_WINDOW)
        .expect("the fake app window");
    assert_eq!(fake["process_name"], "fakeapp.exe");
    assert_eq!(fake["password_manager"], false);
    assert_eq!(fake["elevated"], false);
    assert!(fake["bounds"]["width"].as_u64().unwrap() > 0);
    let password = windows
        .iter()
        .find(|window| window["window_id"] == FAKE_PASSWORD_MANAGER)
        .expect("the password manager fixture");
    assert_eq!(password["password_manager"], true);
    let elevated = windows
        .iter()
        .find(|window| window["window_id"] == FAKE_ELEVATED)
        .expect("the elevated fixture");
    assert_eq!(elevated["elevated"], true);

    let apps: Value = fixture.get("/v1/computer/apps").json().expect("apps");
    let apps = apps["apps"].as_array().expect("array");
    assert!(apps.iter().any(|app| app["name"] == "fakeapp.exe"));
    assert!(apps.iter().any(|app| app["password_manager"] == true));
}

#[test]
fn the_tree_is_bounded_and_carries_stable_element_ids() {
    let fixture = Fixture::start();
    let tree = fixture.snapshot(FAKE_WINDOW);
    let snapshot = tree["snapshot"].as_str().expect("snapshot id");
    assert!(snapshot.starts_with("snap-fake-"));
    assert!(tree["node_count"].as_u64().expect("node count") >= 8);
    assert_eq!(tree["truncated"], false);
    let root = &tree["root"];
    assert_eq!(root["role"], "window");
    let edit = Fixture::find_node(root, "0.2").expect("the edit node");
    assert_eq!(edit["role"], "edit");
    assert!(
        edit["patterns"]
            .as_array()
            .expect("patterns")
            .iter()
            .any(|pattern| pattern == "set_value")
    );
    let button = Fixture::find_node(root, "0.1").expect("the button node");
    assert_eq!(button["role"], "button");
    assert!(button["bounds"]["width"].as_u64().unwrap() > 0);
}

#[test]
fn the_screenshot_is_a_png_with_a_digest_and_dimensions() {
    let fixture = Fixture::start();
    let shot: Value = fixture
        .get(&format!("/v1/computer/screenshot?window={FAKE_WINDOW}"))
        .json()
        .expect("screenshot");
    assert_eq!(shot["width"], 96);
    assert_eq!(shot["height"], 64);
    let digest = shot["sha256"].as_str().expect("sha256");
    assert_eq!(digest.len(), 64);
    assert!(
        digest
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    );
    let png = shot["png_base64"].as_str().expect("png_base64");
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png)
        .expect("base64");
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    );
}

#[test]
fn a_semantic_action_returns_a_receipt_and_changes_the_tree() {
    let fixture = Fixture::start();
    let tree = fixture.snapshot(FAKE_WINDOW);
    let snapshot = tree["snapshot"].as_str().expect("snapshot").to_string();
    let response = fixture.post(
        "/v1/computer/action",
        &json!({
            "window": FAKE_WINDOW,
            "snapshot": snapshot,
            "element": "0.2",
            "action": "set_value",
            "value": "Ada",
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let receipt: Value = response.json().expect("receipt");
    let receipt = &receipt["receipt"];
    assert_eq!(receipt["driver"], "fake");
    assert_eq!(receipt["tier"], "t1");
    assert_eq!(receipt["action"], "set_value");
    assert_eq!(receipt["sent"], true);
    assert_eq!(receipt["effect_verified"], true);
    assert!(receipt["snapshot_after"].as_str().is_some());
    assert!(
        receipt["audit_id"]
            .as_str()
            .expect("audit id")
            .starts_with("audit-")
    );
    assert!(receipt["at"].as_str().expect("at").ends_with('Z'));

    let after = fixture.snapshot(FAKE_WINDOW);
    let edit = Fixture::find_node(&after["root"], "0.2").expect("edit");
    assert_eq!(edit["value"], "Ada");
}

#[test]
fn tier_two_requires_consent_and_refuses_system_shortcuts_and_unknown_keys() {
    let fixture = Fixture::start();
    let response = fixture.post(
        "/v1/computer/type",
        &json!({"window": FAKE_WINDOW, "text": "hello", "consent": false}),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), "computer_consent_required");

    let response = fixture.post(
        "/v1/computer/type",
        &json!({"window": FAKE_WINDOW, "text": "hello", "consent": true}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let typed: Value = response.json().expect("typed");
    assert_eq!(typed["receipt"]["tier"], "t2");
    assert_eq!(typed["receipt"]["action"], "type");

    let response = fixture.post(
        "/v1/computer/key",
        &json!({
            "window": FAKE_WINDOW,
            "modifiers": ["alt"],
            "keys": ["f4"],
            "consent": true,
        }),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), "computer_refused");
    let body = response.api_error().expect("envelope");
    assert_eq!(
        body.details()
            .and_then(|details| details.get("refusal"))
            .and_then(Value::as_str),
        Some("system_shortcut")
    );

    let response = fixture.post(
        "/v1/computer/key",
        &json!({"window": FAKE_WINDOW, "keys": ["sleep"], "consent": true}),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), "computer_invalid_action");
}

#[test]
fn password_managers_elevated_and_inaccessible_targets_are_refused_by_the_engine() {
    let fixture = Fixture::start();
    for window in [FAKE_PASSWORD_MANAGER, FAKE_ELEVATED, 9004] {
        let response = fixture.post("/v1/computer/tree", &json!({"window": window}));
        assert_eq!(response.status, 403, "window {window}: {}", response.text());
        let body = response.api_error().expect("envelope");
        assert_eq!(body.code(), ErrorCode::ComputerRefused);
        let refusal = body
            .details()
            .and_then(|details| details.get("refusal"))
            .and_then(Value::as_str)
            .expect("refusal detail");
        assert!(["password_manager", "elevated", "inaccessible"].contains(&refusal));
    }
    // An unknown window is a 404, not a refusal.
    let response = fixture.post("/v1/computer/tree", &json!({"window": 12345}));
    assert_eq!(response.status, 404);
    assert_eq!(error_code(&response), "computer_window_not_found");
}

#[test]
fn stale_snapshots_and_invalid_action_bodies_are_typed_refusals() {
    let fixture = Fixture::start();
    let response = fixture.post(
        "/v1/computer/action",
        &json!({
            "window": FAKE_WINDOW,
            "snapshot": "snap-fake-does-not-exist",
            "element": "0.1",
            "action": "invoke",
        }),
    );
    assert_eq!(response.status, 409);
    assert_eq!(error_code(&response), "computer_snapshot_stale");

    let tree = fixture.snapshot(FAKE_WINDOW);
    let snapshot = tree["snapshot"].as_str().expect("snapshot");
    for body in [
        json!({"window": FAKE_WINDOW, "snapshot": snapshot, "element": "0.2", "action": "set_value"}),
        json!({"window": FAKE_WINDOW, "snapshot": snapshot, "element": "0.2", "action": "scroll"}),
        json!({"window": FAKE_WINDOW, "snapshot": snapshot, "element": "0.1", "action": "invoke", "value": "x"}),
    ] {
        let response = fixture.post("/v1/computer/action", &body);
        assert_eq!(response.status, 422, "{}", response.text());
        assert_eq!(error_code(&response), "computer_invalid_action");
    }
    let response = fixture.post(
        "/v1/computer/action",
        &json!({
            "window": FAKE_WINDOW,
            "snapshot": snapshot,
            "element": "0.0",
            "action": "invoke",
        }),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), "computer_action_unsupported");
}

#[test]
fn waits_match_and_a_timeout_is_a_result() {
    let fixture = Fixture::start();
    let response = fixture.post(
        "/v1/computer/wait",
        &json!({"window": FAKE_WINDOW, "kind": "window_title", "text": "fake app"}),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let matched: Value = response.json().expect("wait");
    assert_eq!(matched["matched"], true);
    assert!(matched["snapshot"].as_str().is_some());

    let response = fixture.post(
        "/v1/computer/wait",
        &json!({
            "window": FAKE_WINDOW,
            "kind": "text",
            "text": "not-present-anywhere",
            "timeout_ms": 30,
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let timeout: Value = response.json().expect("wait");
    assert_eq!(timeout["matched"], false);
    assert!(timeout["waited_ms"].as_u64().expect("waited") >= 20);
}

#[test]
fn the_action_log_is_durable_and_bounded() {
    let fixture = Fixture::start();
    let tree = fixture.snapshot(FAKE_WINDOW);
    let snapshot = tree["snapshot"].as_str().expect("snapshot").to_string();
    for value in ["one", "two"] {
        let response = fixture.post(
            "/v1/computer/action",
            &json!({
                "window": FAKE_WINDOW,
                "snapshot": snapshot,
                "element": "0.2",
                "action": "set_value",
                "value": value,
            }),
        );
        assert_eq!(response.status, 200, "{}", response.text());
    }
    let response = fixture.get("/v1/computer/audit?window=9001&limit=10");
    assert_eq!(response.status, 200, "{}", response.text());
    let audit: Value = response.json().expect("audit");
    assert!(audit["total"].as_u64().unwrap() >= 2);
    let entries = audit["entries"].as_array().expect("entries");
    assert_eq!(entries[0]["action"], "set_value");
    assert_eq!(entries[0]["tier"], "t1");
    assert!(entries[0]["effect_verified"].as_bool().unwrap());
    assert_ne!(entries[0]["audit_id"], entries[1]["audit_id"]);
    let filtered = fixture.get("/v1/computer/audit?window=424242");
    let filtered: Value = filtered.json().expect("filtered audit");
    assert_eq!(filtered["total"], 0);

    // The log is a real file in the data directory, one JSON object per line.
    let log = fixture
        .engine
        .data_dir
        .native()
        .join("computer-audit.jsonl");
    let text = std::fs::read_to_string(&log).expect("audit log file");
    assert!(text.lines().count() >= 2);
    for line in text.lines() {
        let entry: Value = serde_json::from_str(line).expect("a JSON line");
        assert!(entry["audit_id"].as_str().is_some());
    }
}

#[test]
fn an_unsupported_platform_is_a_typed_unavailable_not_a_failure() {
    let fixture = Fixture::start_with(&[("CODEDON_COMPUTER_DRIVER", "off")]);
    let status: Value = fixture.get("/v1/computer/status").json().expect("status");
    assert_eq!(status["capabilities"]["available"], false);
    assert_eq!(status["capabilities"]["driver"], "unsupported");
    assert!(status["capabilities"]["reason"].as_str().is_some());

    let response = fixture.get("/v1/computer/windows");
    assert_eq!(response.status, 501, "{}", response.text());
    assert_eq!(error_code(&response), "computer_unavailable");
    let response = fixture.post("/v1/computer/tree", &json!({"window": 1}));
    assert_eq!(response.status, 501);
}

#[test]
fn every_computer_route_is_in_the_contract_table() {
    for path in [
        "/v1/computer/status",
        "/v1/computer/apps",
        "/v1/computer/windows",
        "/v1/computer/tree",
        "/v1/computer/screenshot",
        "/v1/computer/action",
        "/v1/computer/type",
        "/v1/computer/key",
        "/v1/computer/wait",
        "/v1/computer/audit",
    ] {
        assert!(
            ROUTES.iter().any(|route| route.path == path),
            "{path} is not in the route table"
        );
    }
}
