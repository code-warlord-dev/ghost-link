use std::time::Duration;

use ghost_link_core::Redacted;
use ghost_link_opencode::{
    Delivery, OpencodeClient, OpencodeError, PermissionDecision, PromptRequest, Url,
};
use serde_json::json;

const TEST_PASSWORD: &str = "not-a-real-password";

fn client_for(base_url: &str) -> Result<OpencodeClient, OpencodeError> {
    OpencodeClient::new(
        Url::parse(base_url).expect("parse base URL"),
        Redacted::new(TEST_PASSWORD.to_owned()),
        Duration::from_secs(2),
    )
}

#[test]
fn accepts_loopback_http_and_https_base_urls() {
    let accepted = [
        "http://127.0.0.1:4096/",
        "http://127.0.0.1/",
        "http://127.1.2.3:4096/",
        "http://localhost:4096/",
        "http://LOCALHOST:4096/",
        "http://[::1]:4096/",
        "https://127.0.0.1:4096/",
        "https://localhost:4096/",
        "https://[::1]:4096/",
    ];
    for url in accepted {
        let client = client_for(url).unwrap_or_else(|error| panic!("{url} rejected: {error}"));
        let debug = format!("{client:?}");
        assert!(!debug.contains(TEST_PASSWORD));
        assert!(debug.contains("[REDACTED]"));
    }
}

#[test]
fn rejects_non_loopback_credentials_path_query_fragment_and_scheme() {
    let rejected = [
        "https://example.com/",
        "http://example.com/",
        "http://192.168.1.10:4096/",
        "http://0.0.0.0:4096/",
        "http://[::ffff:127.0.0.1]:4096/",
        "http://user:secret-password@127.0.0.1:4096/",
        "http://opencode:secret-password@127.0.0.1:4096/",
        "http://127.0.0.1:4096/api",
        "http://127.0.0.1:4096/?auth_token=secret",
        "http://127.0.0.1:4096/#fragment",
        "ftp://127.0.0.1/",
    ];
    for url in rejected {
        let error = client_for(url).expect_err("URL must be rejected");
        assert!(matches!(error, OpencodeError::InvalidBaseUrl));
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains("secret"));
        assert!(!rendered.contains(TEST_PASSWORD));
    }
}

#[test]
fn rejects_zero_request_timeout() {
    let url = Url::parse("http://127.0.0.1:4096/").expect("parse base URL");
    let error = OpencodeClient::new(url, Redacted::new(TEST_PASSWORD.to_owned()), Duration::ZERO)
        .expect_err("zero timeout rejected");
    assert!(matches!(error, OpencodeError::InvalidTimeout));
    assert!(!format!("{error} {error:?}").contains(TEST_PASSWORD));
}

#[tokio::test]
async fn rejects_empty_identifiers_before_network_calls() {
    let client = client_for("http://127.0.0.1:9/").expect("client builds");
    let prompt = PromptRequest {
        id: Some("msg_test_1".to_owned()),
        text: "Hello".to_owned(),
        delivery: Delivery::Queue,
        resume: Some(true),
    };

    let errors = [
        client
            .prompt("", &prompt)
            .await
            .expect_err("empty session id"),
        client
            .interrupt("", true)
            .await
            .expect_err("empty session id"),
        client
            .session_messages("")
            .await
            .expect_err("empty session id"),
        client
            .reply_permission("", "per_test_001", PermissionDecision::Once)
            .await
            .expect_err("empty session id"),
        client
            .reply_permission("ses_perm_1", "", PermissionDecision::Once)
            .await
            .expect_err("empty request id"),
        client
            .delete_saved_permission("")
            .await
            .expect_err("empty permission id"),
        client
            .reply_form("", "frm_test_001", &json!({}))
            .await
            .expect_err("empty session id"),
        client
            .reply_form("ses_form_1", "", &json!({}))
            .await
            .expect_err("empty form id"),
        client
            .cancel_form("", "frm_test_001", None)
            .await
            .expect_err("empty session id"),
        client
            .cancel_form("ses_form_1", "", None)
            .await
            .expect_err("empty form id"),
    ];
    for error in errors {
        match &error {
            OpencodeError::InvalidRequest(message) => {
                assert!(message.contains("must not be empty"));
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains(TEST_PASSWORD));
    }
}
