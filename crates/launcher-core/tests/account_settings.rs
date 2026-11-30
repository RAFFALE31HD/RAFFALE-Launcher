use launcher_core::accounts::endpoints::{Endpoints, resolve_client_id};

#[test]
fn override_precedes_build_default() {
    assert_eq!(
        resolve_client_id(Some("local"), Some("build")).unwrap(),
        "local"
    );
    assert_eq!(resolve_client_id(None, Some("build")).unwrap(), "build");
    assert!(resolve_client_id(None, None).is_err());
    assert!(resolve_client_id(Some(" "), Some("build")).is_err());
}

#[test]
fn test_endpoints_do_not_change_production() {
    let mock = Endpoints::local_fixture("http://127.0.0.1:8001").unwrap();
    assert_eq!(mock.token.host_str(), Some("127.0.0.1"));
    assert_eq!(
        Endpoints::production().token.host_str(),
        Some("login.microsoftonline.com")
    );
    assert!(Endpoints::local_fixture("https://example.org").is_err());
}
