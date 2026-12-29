use std::path::Path;
use std::time::Duration;

use ghost_link_core::Redacted;
use ghost_link_opencode::{
    CreateSessionRequest, Delivery, MAX_SESSION_LIST_LIMIT, ModelRef, OpencodeClient,
    OpencodeError, PermissionDecision, PromptRequest, SessionLocation, Url,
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
            .session_permissions("")
            .await
            .expect_err("empty session id"),
        client
            .session_forms("")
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

#[tokio::test]
async fn rejects_invalid_session_ids_paths_and_limits_before_network_calls() {
    let client = client_for("http://127.0.0.1:9/").expect("client builds");

    for value in [
        "",
        "ses.bad",
        "ses/bad",
        "..",
        "../ses",
        "ses bad",
        "ses@bad",
        "ses\n",
        "ses_ok:extra",
    ] {
        let error = client
            .get_session(value)
            .await
            .expect_err("unsafe session id rejected");
        match &error {
            OpencodeError::InvalidRequest(message) => {
                assert!(
                    message.contains("session_id"),
                    "unexpected message: {message}"
                );
                if !value.is_empty() {
                    assert!(!message.contains(value));
                }
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert!(!format!("{error} {error:?}").contains(TEST_PASSWORD));
        for error in [
            client
                .session_permissions(value)
                .await
                .expect_err("unsafe session id rejected"),
            client
                .session_forms(value)
                .await
                .expect_err("unsafe session id rejected"),
        ] {
            match &error {
                OpencodeError::InvalidRequest(message) => {
                    assert!(
                        message.contains("session_id"),
                        "unexpected message: {message}"
                    );
                    if !value.is_empty() {
                        assert!(!message.contains(value));
                    }
                }
                other => panic!("unexpected error variant: {other:?}"),
            }
            assert!(!format!("{error} {error:?}").contains(TEST_PASSWORD));
        }
    }
    let too_long = "a".repeat(129);
    assert!(matches!(
        client.get_session(&too_long).await,
        Err(OpencodeError::InvalidRequest(_))
    ));
    assert!(matches!(
        client.session_permissions(&too_long).await,
        Err(OpencodeError::InvalidRequest(_))
    ));
    assert!(matches!(
        client.session_forms(&too_long).await,
        Err(OpencodeError::InvalidRequest(_))
    ));

    for directory in ["/", "relative/path", "./relative", "/home/test/../etc", ""] {
        let error = client
            .list_sessions(Path::new(directory), 10)
            .await
            .expect_err("unsafe directory rejected");
        assert!(
            matches!(error, OpencodeError::InvalidRequest(_)),
            "{directory:?}: {error:?}"
        );
        assert!(!format!("{error} {error:?}").contains(TEST_PASSWORD));
    }
    for limit in [0, MAX_SESSION_LIST_LIMIT + 1, u32::MAX] {
        let error = client
            .list_sessions(Path::new("/home/test/project"), limit)
            .await
            .expect_err("invalid limit rejected");
        assert!(matches!(error, OpencodeError::InvalidRequest(_)));
    }

    for directory in [
        std::path::PathBuf::from("relative"),
        std::path::PathBuf::from("/"),
    ] {
        let request = CreateSessionRequest {
            id: Some("ses_test_1".to_owned()),
            location: SessionLocation { directory },
            title: None,
        };
        let error = client
            .create_session(&request)
            .await
            .expect_err("invalid session location rejected");
        assert!(matches!(error, OpencodeError::InvalidRequest(_)));
    }
}

#[tokio::test]
async fn rejects_invalid_model_references_and_directories_before_network_calls() {
    let client = client_for("http://127.0.0.1:9/").expect("client builds");

    for directory in ["/", "relative/path", "./relative", "/home/test/../etc", ""] {
        let error = client
            .list_models(Path::new(directory))
            .await
            .expect_err("unsafe directory rejected");
        assert!(
            matches!(error, OpencodeError::InvalidRequest(_)),
            "{directory:?}: {error:?}"
        );
        assert!(!format!("{error} {error:?}").contains(TEST_PASSWORD));
    }

    let valid = ModelRef {
        id: "mock-model".to_owned(),
        provider_id: "mockmock".to_owned(),
        variant: None,
    };
    let error = client
        .set_session_model("", &valid)
        .await
        .expect_err("empty session id rejected");
    assert!(matches!(error, OpencodeError::InvalidRequest(_)));

    for session_id in ["../ses", "ses/bad", "ses.bad", "ses bad", "ses\n"] {
        let error = client
            .set_session_model(session_id, &valid)
            .await
            .expect_err("unsafe session id rejected");
        assert!(matches!(error, OpencodeError::InvalidRequest(_)));
    }

    let long_id = "m".repeat(257);
    let long_provider = "p".repeat(129);
    let long_variant = "v".repeat(65);
    let invalid_models = [
        ("", "mockmock", None),
        ("mock model", "mockmock", None),
        ("../mock-model", "mockmock", None),
        ("mock?model", "mockmock", None),
        ("mock\nmodel", "mockmock", None),
        ("mock-model", "", None),
        ("mock-model", "mock/mock", None),
        ("mock-model", "..", None),
        ("mock-model", "mock mock", None),
        ("mock-model", "mockmock", Some("")),
        ("mock-model", "mockmock", Some("high low")),
        ("mock-model", "mockmock", Some("high\n")),
        (long_id.as_str(), "mockmock", None),
        ("mock-model", long_provider.as_str(), None),
        ("mock-model", "mockmock", Some(long_variant.as_str())),
    ];
    for (id, provider, variant) in invalid_models {
        let model = ModelRef {
            id: id.to_owned(),
            provider_id: provider.to_owned(),
            variant: variant.map(str::to_owned),
        };
        let error = client
            .set_session_model("ses_test_1", &model)
            .await
            .expect_err("invalid model reference rejected");
        match &error {
            OpencodeError::InvalidRequest(message) => {
                assert!(!message.contains(TEST_PASSWORD));
                if !id.is_empty() {
                    assert!(!message.contains(id), "raw model leaked: {message}");
                }
                if !provider.is_empty() {
                    assert!(
                        !message.contains(provider),
                        "raw provider leaked: {message}"
                    );
                }
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }
}
