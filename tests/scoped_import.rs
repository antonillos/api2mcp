use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn command(cwd: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_api2mcp"));
    command.current_dir(cwd);
    command
}

fn import(cwd: &Path, definition: &Path, name: &str, options: &[&str]) -> Output {
    command(cwd)
        .arg("import")
        .arg(definition)
        .args(["--name", name, "--allow", "health"])
        .args(options)
        .output()
        .unwrap()
}

fn fixture() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/collection.json"
    ))
}

fn assert_success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn project_import_resolves_definition_relative_to_the_explicit_project() {
    let cwd = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().to_str().unwrap();
    let definitions = project.path().join(".api2mcp/definitions");
    fs::create_dir_all(&definitions).unwrap();
    let definition = definitions.join("monitoring.json");
    fs::copy(fixture(), &definition).unwrap();

    let options = ["--scope", "project", "--project-root", root];
    assert_success(import(cwd.path(), &definition, "monitoring", &options));

    let catalog = project.path().join(".api2mcp/catalogs/monitoring.yaml");
    let original = fs::read(&catalog).unwrap();
    let yaml: serde_json::Value = serde_yaml_ng::from_slice(&original).unwrap();
    assert_eq!(
        Path::new(yaml["spec"].as_str().unwrap()),
        Path::new("../definitions/monitoring.json")
    );
    assert!(!cwd.path().join(".api2mcp").exists());
    assert_success(
        command(cwd.path())
            .args(["validate", "--config"])
            .arg(&catalog)
            .output()
            .unwrap(),
    );

    assert!(
        !import(cwd.path(), &definition, "monitoring", &options)
            .status
            .success()
    );
    assert_eq!(fs::read(catalog).unwrap(), original);
}

#[test]
fn global_import_uses_the_default_xdg_config_directory() {
    let cwd = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    assert_success(
        command(cwd.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .arg("import")
            .arg(fixture())
            .args(["--name", "monitoring", "--scope", "global"])
            .output()
            .unwrap(),
    );
    assert!(
        home.path()
            .join(".config/api2mcp/catalogs/monitoring.yaml")
            .is_file()
    );
    assert!(!cwd.path().join(".api2mcp").exists());
}

#[test]
fn global_import_uses_an_absolute_xdg_config_home() {
    let cwd = tempfile::tempdir().unwrap();
    let config = cwd.path().join("custom/conf");
    assert_success(
        command(cwd.path())
            .env("XDG_CONFIG_HOME", &config)
            .arg("import")
            .arg(fixture())
            .args(["--name", "monitoring", "--scope", "global"])
            .output()
            .unwrap(),
    );
    assert!(config.join("api2mcp/catalogs/monitoring.yaml").is_file());
}

#[test]
fn managed_destination_rejects_conflicting_options_and_invalid_names() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().to_str().unwrap();
    for options in [
        vec!["--scope", "project"],
        vec!["--project-root", root],
        vec!["--scope", "global", "--project-root", root],
        vec!["--scope", "global", "--output", "outside.yaml"],
    ] {
        assert!(
            !import(project.path(), fixture(), "monitoring", &options)
                .status
                .success()
        );
    }
    let options = ["--scope", "project", "--project-root", root];
    assert!(
        !import(project.path(), fixture(), "../outside", &options)
            .status
            .success()
    );
    assert!(!project.path().join(".api2mcp").exists());
    assert!(!project.path().join("outside.yaml").exists());
}

#[cfg(unix)]
#[test]
fn managed_destination_does_not_follow_storage_symlinks() {
    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), project.path().join(".api2mcp")).unwrap();
    let root = project.path().to_str().unwrap();
    let options = ["--scope", "project", "--project-root", root];
    assert!(
        !import(project.path(), fixture(), "monitoring", &options)
            .status
            .success()
    );
    assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
}
