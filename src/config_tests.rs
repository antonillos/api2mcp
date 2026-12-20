use super::{ApiSpec, bearer_header, config_read_error, decode_keychain};
use serde_json::json;

#[test]
fn config_read_errors_are_actionable_and_redacted() {
    use std::io::{Error, ErrorKind};
    for (kind, expected) in [
        (ErrorKind::NotFound, "file not found"),
        (ErrorKind::PermissionDenied, "permission denied"),
        (ErrorKind::Other, "check the --config path"),
    ] {
        let message = config_read_error(Error::new(kind, "secret-value"));
        assert!(message.contains(expected));
        assert!(!message.contains("secret-value"));
    }
}

#[test]
fn strips_keychain_newline_and_protects_the_bearer_header() {
    let token = decode_keychain(true, b"test-token\n".to_vec()).unwrap();
    let value = bearer_header(&token).unwrap();
    assert_eq!(value, "Bearer test-token");
    assert!(value.is_sensitive());
    assert!(decode_keychain(true, vec![0xff]).is_err());
    assert_eq!(
        decode_keychain(false, b"test-token".to_vec()),
        Err("Keychain lookup failed")
    );
    for invalid in ["", "two words", "a\rb", "a\nb", "café"] {
        assert!(bearer_header(invalid).is_err());
    }
}

#[test]
fn invalid_credential_references_are_rejected_before_lookup() {
    for extra in [
        json!({"keychain":"service"}),
        json!({"account":"user"}),
        json!({"token_env":" "}),
    ] {
        let mut config = json!({"name":"pets","file":"missing","allow":["getPet"]});
        config
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let spec: ApiSpec = serde_json::from_value(config).unwrap();
        assert_eq!(
            spec.validate_references(),
            Err("Invalid credential reference")
        );
    }
}

#[test]
fn keychain_startup_validation_retains_only_the_credential_reference() {
    let op =
        crate::import::operation("getPet", "GET", "https://pets.example.test", "/pets").unwrap();
    let mut tools = [op];
    let invalid = ApiSpec::assign_keychain(&mut tools, "service", "account", |_, _| Ok(" ".into()));
    assert_eq!(invalid, Err("Invalid bearer token"));
    assert!(tools[0].keychain.is_none());

    ApiSpec::assign_keychain(&mut tools, "service", "account", |service, account| {
        assert_eq!((service, account), ("service", "account"));
        Ok("startup-token".into())
    })
    .unwrap();
    assert!(tools[0].auth.is_none());
    let keychain = tools[0].keychain.as_ref().unwrap();
    assert_eq!(
        (keychain.service.as_str(), keychain.account.as_str()),
        ("service", "account")
    );
}
