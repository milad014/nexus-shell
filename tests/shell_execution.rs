use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

fn mx(args: &[&str], cwd: Option<&std::path::Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command.output().expect("MILI command should launch")
}

fn temp_dir(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("mili-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&path).expect("temporary directory should be created");
    path
}

#[test]
fn executes_pipelines_and_conditionals() {
    let output = mx(
        &[
            "-c",
            "printf hello | tr a-z A-Z; false || printf fallback; true && printf success",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "HELLOfallbacksuccess"
    );
}

#[test]
fn performs_variable_expansion_field_splitting_and_command_substitution() {
    let output = mx(
        &[
            "-c",
            r#"export MILI_IT_VALUE='alpha beta'; printf '[%s]' $MILI_IT_VALUE; printf '<%s>' "$(printf nested)""#,
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "[alpha][beta]<nested>"
    );
}

#[test]
fn performs_output_redirection_and_append() {
    let directory = temp_dir("redirect");
    let file = directory.join("output.txt");
    let command = format!(
        "printf first > {}; printf second >> {}; cat {}",
        file.display(),
        file.display(),
        file.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "firstsecond");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn expands_unquoted_globs_but_preserves_quoted_patterns() {
    let directory = temp_dir("glob");
    fs::write(directory.join("one.rs"), "").unwrap();
    fs::write(directory.join("two.rs"), "").unwrap();
    let output = mx(&["-c", "printf '%s,' *.rs"], Some(&directory));
    assert!(output.status.success());
    let rendered = String::from_utf8_lossy(&output.stdout);
    assert!(rendered.contains("one.rs"));
    assert!(rendered.contains("two.rs"));
    let quoted = mx(&["-c", "printf '%s' '*.rs'"], Some(&directory));
    assert_eq!(String::from_utf8_lossy(&quoted.stdout), "*.rs");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn runs_multiline_script_files() {
    let directory = temp_dir("script");
    let script = directory.join("test.mx");
    fs::write(
        &script,
        r#"export MILI_SCRIPT_TEST=ready
printf '<%s>' "$MILI_SCRIPT_TEST"
printf done
"#,
    )
    .unwrap();
    let output = mx(
        &["run", script.to_str().expect("script path should be UTF-8")],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "<ready>done");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn rejects_malformed_syntax_with_nonzero_status() {
    let output = mx(&["-c", "printf hello |"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("syntax error"));
}

#[test]
fn supports_input_and_stderr_redirection() {
    let directory = temp_dir("input-redirection");
    let input = directory.join("input.txt");
    let errors = directory.join("errors.txt");
    fs::write(&input, "input-data").unwrap();
    let command = format!(
        "cat < {}; sh -c 'printf stderr-data >&2' 2> {}",
        input.display(),
        errors.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "input-data");
    assert_eq!(fs::read_to_string(&errors).unwrap(), "stderr-data");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn backgrounds_conditional_command_lists_as_one_job() {
    let output = mx(
        ["-c", "sleep 0.02 && printf background-list &"].as_slice(),
        None,
    );
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("started"));
}

#[test]
fn supports_legacy_backtick_command_substitution() {
    let tick = char::from(96);
    let command = format!("printf '%s' \"{tick}printf '%s %s' legacy substitution{tick}\"");
    let output = mx(&["-c", &command], None);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "legacy substitution"
    );
}

fn mx_with_config(args: &[&str], config: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mx"))
        .args(args)
        .env("MILI_CONFIG_HOME", config)
        .output()
        .expect("MILI command should launch")
}

#[test]
fn structured_workflows_support_dry_run_parameters_and_failure_conditions() {
    let config = temp_dir("structured-workflow");
    let installed = mx_with_config(&["plugin", "install", "workflow-recorder"], &config);
    assert!(installed.status.success());

    let workflows = config.join("mili/workflows");
    fs::create_dir_all(&workflows).unwrap();
    let result_file = config.join("workflow-result.txt");
    let skipped_file = config.join("workflow-skipped.txt");
    let document = r#"version = 1

[params]
value = "default"

[settings]
on_failure = "continue"

[[steps]]
name = "Fail intentionally"
run = "false"
when = "always"

[[steps]]
name = "Skip success-only step"
run = "printf no > '__SKIPPED__'"
when = "success"

[[steps]]
name = "Handle failure"
run = "printf {{value}} > '__RESULT__'"
when = "failure"

[[steps]]
name = "Always report last exit"
run = "printf '{{last_exit}}' >> '__RESULT__'"
when = "always"
"#
    .replace("__SKIPPED__", &skipped_file.display().to_string())
    .replace("__RESULT__", &result_file.display().to_string());
    fs::write(workflows.join("conditional.toml"), document).unwrap();

    let dry_run = mx_with_config(
        &[
            "workflow",
            "run",
            "conditional",
            "--dry-run",
            "--set=value=preview",
        ],
        &config,
    );
    assert!(
        dry_run.status.success(),
        "{}",
        String::from_utf8_lossy(&dry_run.stderr)
    );
    assert!(String::from_utf8_lossy(&dry_run.stdout).contains("preview"));
    assert!(!result_file.exists());
    assert!(!skipped_file.exists());

    let run = mx_with_config(
        &["workflow", "run", "conditional", "--set=value=executed"],
        &config,
    );
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(fs::read_to_string(&result_file).unwrap(), "executed0");
    assert!(!skipped_file.exists());

    fs::remove_dir_all(config).unwrap();
}
