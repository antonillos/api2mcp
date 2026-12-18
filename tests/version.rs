use std::process::Command;

#[test]
fn version_flags_report_the_package_version_and_build_timestamp() {
    let expected = format!(
        "api2mcp {} ({})\n",
        env!("CARGO_PKG_VERSION"),
        env!("API2MCP_BUILD_DATE")
    );

    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_api2mcp"))
            .arg(flag)
            .output()
            .expect("api2mcp should run");

        assert!(output.status.success(), "{flag}: {}", output.status);
        assert!(output.stderr.is_empty(), "{flag}: {:?}", output.stderr);
        assert_eq!(output.stdout, expected.as_bytes(), "{flag}");
    }
}
