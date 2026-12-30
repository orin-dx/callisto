use super::*;

/// `npm --registry`, `uv publish --publish-url` and a cargo registry token
/// are sent to whatever endpoint they are given, so no `http://` registry
/// may be bound -- loopback included, since the exception only ever existed
/// to let a test harness serve a registry over the wire.
#[test]
fn plain_http_is_rejected_for_every_host_including_loopback() {
    for raw in [
        "http://registry.example.com/",
        "http://192.168.1.10:4873/",
        "http://127.0.0.1:8765/",
        "http://[::1]:8765/",
        "http://localhost:8765/simple/",
        "sparse+http://127.0.0.1:8765/index/",
        "sparse+http://nexus.internal/repository/crates/",
    ] {
        let reason = canonical_registry_url(raw).expect_err(&format!("cleartext registry accepted: {raw}"));
        assert_eq!(reason, "registry URL scheme must be https");
    }
}

#[test]
fn https_is_accepted_with_and_without_the_sparse_marker() {
    for raw in [
        "https://registry.example.com/",
        "https://nexus.internal/crates/",
        "sparse+https://nexus.internal/repository/crates/",
        "https://[::1]:8765/",
    ] {
        assert!(canonical_registry_url(raw).is_ok(), "https must stay accepted: {raw}");
    }
}

#[test]
fn a_non_http_scheme_is_rejected_by_the_same_rule() {
    for raw in ["ftp://registry.example.com/", "file:///tmp/index"] {
        assert!(canonical_registry_url(raw).is_err(), "{raw} must be rejected");
    }
}

#[test]
fn an_ipv6_endpoint_is_bracketed_exactly_once() {
    let binding = RegistryBindingV1 {
        scheme: "https".to_owned(),
        host: "[::1]".to_owned(),
        effective_port: Some(8765),
        path: "/".to_owned(),
    };
    assert_eq!(binding.endpoint(), "https://[::1]:8765/");
}
