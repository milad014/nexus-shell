use std::{
    fs,
    io::{Read, Write},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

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
fn interactive_pty_preserves_terminal_job_control_after_interrupt_stop_and_fg() {
    let directory = temp_dir("pty-job-control");
    let config_home = directory.join("config");
    fs::create_dir_all(config_home.join("mili")).unwrap();
    fs::write(config_home.join("mili/milirc"), "if true; then\n").unwrap();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_mx"));
    command.cwd(&directory);
    command.env("HOME", &directory);
    command.env("MILI_CONFIG_HOME", &config_home);
    let mut child = pair.slave.spawn_command(command).unwrap();
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let (sender, receiver) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut buffer = [0_u8; 2048];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(size) => {
                    if sender.send(buffer[..size].to_vec()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });

    let mut output = Vec::new();
    let wait_for = |output: &mut Vec<u8>, needle: &str, timeout: Duration| {
        let deadline = Instant::now() + timeout;
        while !String::from_utf8_lossy(output).contains(needle) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "PTY did not emit {needle:?}: {}",
                String::from_utf8_lossy(output)
            );
            match receiver.recv_timeout(remaining) {
                Ok(bytes) => output.extend(bytes),
                Err(error) => panic!(
                    "PTY read failed while waiting for {needle:?}: {error}; output={}",
                    String::from_utf8_lossy(output)
                ),
            }
        }
    };
    let wait_for_prompt_count = |output: &mut Vec<u8>, count: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let text = String::from_utf8_lossy(output);
            if text.matches("❯ ").count() >= count {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "PTY prompt #{count} missing: {text}");
            match receiver.recv_timeout(remaining) {
                Ok(bytes) => output.extend(bytes),
                Err(error) => panic!(
                    "PTY prompt wait failed: {error}; output={}",
                    String::from_utf8_lossy(output)
                ),
            }
        }
    };

    wait_for_prompt_count(&mut output, 1);
    assert!(String::from_utf8_lossy(&output).contains("milirc"));
    writer.write_all(b"sleep 5\n").unwrap();
    writer.flush().unwrap();
    thread::sleep(Duration::from_millis(200));
    writer.write_all(&[3]).unwrap(); // Ctrl+C to the foreground process group.
    writer.flush().unwrap();
    wait_for_prompt_count(&mut output, 2);

    writer.write_all(b"sleep 5\n").unwrap();
    writer.flush().unwrap();
    thread::sleep(Duration::from_millis(200));
    writer.write_all(&[26]).unwrap(); // Ctrl+Z to stop the foreground process group.
    writer.flush().unwrap();
    wait_for(&mut output, "[1] stopped", Duration::from_secs(3));
    wait_for_prompt_count(&mut output, 3);
    thread::sleep(Duration::from_millis(150));

    writer.write_all(b"fg %1\n").unwrap();
    writer.flush().unwrap();
    wait_for(&mut output, "fg %1", Duration::from_secs(2));
    thread::sleep(Duration::from_millis(200));
    writer.write_all(&[3]).unwrap();
    writer.flush().unwrap();
    wait_for_prompt_count(&mut output, 4);

    writer.write_all(b"printf 'PTY_RESTORED\\n'\n").unwrap();
    writer.flush().unwrap();
    wait_for(&mut output, "PTY_RESTORED", Duration::from_secs(3));
    writer.write_all(b"exit\n").unwrap();
    writer.flush().unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.exit_code(), 0);
    drop(pair.master);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn login_argv0_runs_loginrc_and_sets_login_environment_for_c_commands() {
    let directory = temp_dir("login-command");
    let config = directory.join("config");
    let home = directory.join("home");
    let workspace = home.join("workspace");
    fs::create_dir_all(config.join("mili")).unwrap();
    fs::create_dir_all(&workspace).unwrap();
    fs::write(
        home.join(".profile"),
        "export MILI_PROFILE_TEST=profile-loaded\ncd \"$HOME/workspace\"\n",
    )
    .unwrap();
    fs::write(
        config.join("mili/loginrc"),
        "export MILI_LOGIN_TEST=loginrc-loaded\n",
    )
    .unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command
        .arg0("-mx")
        .args([
            "-c",
            r#"printf '%s|%s|%s|%s|%s' "$MILI_LOGIN_SHELL" "$SHELL" "$MILI_PROFILE_TEST" "$MILI_LOGIN_TEST" "$PWD""#,
        ])
        .env("HOME", &home)
        .env("MILI_CONFIG_HOME", &config);
    let output = command.output().unwrap();

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!(
            "1|{}|profile-loaded|loginrc-loaded|{}",
            env!("CARGO_BIN_EXE_mx"),
            workspace.display()
        )
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn login_argv0_reads_noninteractive_script_from_stdin() {
    let directory = temp_dir("login-stdin");
    let config = directory.join("config");
    fs::create_dir_all(config.join("mili")).unwrap();
    fs::write(
        config.join("mili/loginrc"),
        "export MILI_LOGIN_TEST=stdin-loginrc\n",
    )
    .unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command
        .arg0("-mx")
        .env("HOME", &directory)
        .env("MILI_CONFIG_HOME", &config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"printf '%s|%s' \"$MILI_LOGIN_SHELL\" \"$MILI_LOGIN_TEST\"\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();

    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1|stdin-loginrc");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn explicit_login_flag_rejects_non_tty_invocation() {
    let output = mx(&["--login"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires an interactive terminal"));
}

#[test]
fn explicit_login_flag_supports_noninteractive_command_mode() {
    let directory = temp_dir("explicit-login-command");
    let config = directory.join("config");
    fs::create_dir_all(config.join("mili")).unwrap();
    fs::write(
        directory.join(".profile"),
        "export MILI_EXPLICIT_PROFILE=profile-loaded\n",
    )
    .unwrap();
    fs::write(
        config.join("mili/loginrc"),
        "export MILI_EXPLICIT_LOGINRC=loginrc-loaded\n",
    )
    .unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command
        .args([
            "--login",
            "-c",
            "printf '%s|%s' \"$MILI_EXPLICIT_PROFILE\" \"$MILI_EXPLICIT_LOGINRC\"",
        ])
        .env("HOME", &directory)
        .env("MILI_CONFIG_HOME", &config);
    let output = command.output().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "profile-loaded|loginrc-loaded"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn executes_shell_builtins_as_isolated_pipeline_stages() {
    let output = mx(
        &[
            "-c",
            "printf 'alpha\\n' | read value && echo pipeline-read-ok",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "pipeline-read-ok\n"
    );

    let output = mx(
        &[
            "-c",
            "printf 'alpha\\n' | read -r value && echo raw-read-ok",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "raw-read-ok\n");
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
fn executes_compound_and_function_pipeline_stages() {
    let cases = [
        ("if true; then printf hello; fi | cat", "hello"),
        (
            "for item in alpha beta; do printf '%s\\n' \"$item\"; done | wc -l",
            "2\n",
        ),
        ("{ printf grouped; } | cat", "grouped"),
        ("(printf isolated) | cat", "isolated"),
        (
            "greet() { printf '%s\\n' \"$1\"; }; greet hello | tr a-z A-Z",
            "HELLO\n",
        ),
        (
            "case beta in alpha) printf no ;; beta) printf case-ok ;; esac | cat",
            "case-ok",
        ),
        (
            "count=0; while test \"$count\" -lt 2; do printf loop; count=$((count + 1)); done | cat",
            "looploop",
        ),
        ("if true; then printf hello; fi | cat | tr a-z A-Z", "HELLO"),
    ];
    for (script, expected) in cases {
        let output = mx(&["-c", script], None);
        assert!(
            output.status.success(),
            "script failed: {script}\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "unexpected output for {script}"
        );
    }
    let output = mx(
        &["-c", "set -o pipefail; if true; then false; fi | cat"],
        None,
    );
    assert_eq!(output.status.code(), Some(1));

    let output = mx(
        &[
            "-c",
            "for item in a b c d e f g h i j; do printf '%s' \"$item\" | cat | cat; done",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "abcdefghij");

    let output = mx(&["-c", "if true; then printf bg; fi | cat & wait"], None);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("bg"));
}

#[test]
fn bg_resumes_a_stopped_background_job_and_wait_reaps_it() {
    let output = mx(
        &[
            "-c",
            "sleep 1 & kill -STOP %1; bg %1; wait %1; printf resumed",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("resumed"));
}

#[test]
fn compound_commands_apply_trailing_redirections_in_and_out_of_pipelines() {
    let directory = temp_dir("compound-redirection");
    let standalone = directory.join("standalone.txt");
    let pipeline = directory.join("pipeline.txt");

    let standalone_command = format!(
        "if true; then printf standalone; fi > {}",
        standalone.display()
    );
    let output = mx(&["-c", &standalone_command], None);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_to_string(&standalone).unwrap(), "standalone");

    let pipeline_command = format!(
        "if true; then printf pipeline; fi > {} | cat",
        pipeline.display()
    );
    let output = mx(&["-c", &pipeline_command], None);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_to_string(&pipeline).unwrap(), "pipeline");

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn executes_until_loops_from_command_line() {
    let directory = temp_dir("until-loop");
    let marker = directory.join("ready");
    let command = format!(
        "until test -e {}; do touch {}; done",
        marker.display(),
        marker.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(marker.exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn executes_while_loops_and_loop_control_from_command_line() {
    let directory = temp_dir("while-loop");
    let marker = directory.join("marker");
    fs::write(&marker, "ready").unwrap();
    let command = format!(
        "while test -e {}; do rm {}; done",
        marker.display(),
        marker.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!marker.exists());

    let output = mx(
        &[
            "-c",
            "for item in one two; do printf '%s,' $item; break; done",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "one,");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn functions_iterate_implicit_positional_parameters() {
    let output = mx(
        &[
            "-c",
            "collect() { for item; do printf '<%s>' $item; done; printf '|'; printf '<%s>' \"$@\"; }; collect alpha beta",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "<alpha><beta>|<alpha><beta>"
    );
}

#[test]
fn shell_function_return_and_shift_work_in_cli_mode() {
    let output = mx(
        &[
            "-c",
            "report() { shift; printf '%s:%s' $1 $#; return 7; }; report first second third",
        ],
        None,
    );
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "second:2");
}

#[test]
fn executes_literal_here_documents_and_continues_after_the_delimiter() {
    let directory = temp_dir("here-document");
    let file = directory.join("body.txt");
    let command = format!(
        "cat <<'EOF' > {}\nfirst line\nsecond line\nEOF\nprintf done >> {}",
        file.display(),
        file.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "first line\nsecond line\ndone"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn expands_unquoted_here_documents_but_preserves_quoted_delimiters() {
    let directory = temp_dir("here-document-expansion");
    let expanded = directory.join("expanded.txt");
    let literal = directory.join("literal.txt");
    let command = format!(
        "export MILI_HEREDOC_VALUE=expanded; cat <<EOF > {}\n$MILI_HEREDOC_VALUE\nEOF\ncat <<'EOF' > {}\n$MILI_HEREDOC_VALUE\nEOF",
        expanded.display(),
        literal.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(&expanded).unwrap(), "expanded\n");
    assert_eq!(
        fs::read_to_string(&literal).unwrap(),
        "$MILI_HEREDOC_VALUE\n"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn executes_case_patterns_from_command_line() {
    let output = mx(
        &[
            "-c",
            "case report.json in *.json|*.yaml) printf structured ;; *) printf other ;; esac",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "structured");
}

#[test]
fn executes_shell_functions_with_positional_arguments() {
    let output = mx(
        &[
            "-c",
            "greet() { printf '%s:%s:%s' $1 $2 $#; }; greet hello world",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hello:world:2");
}

#[test]
fn brace_groups_execute_in_the_current_shell_context() {
    let output = mx(&["-c", "cd /tmp; { cd /; }; pwd"], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "/\n");
}

#[test]
fn subshell_groups_isolate_environment_and_working_directory() {
    let output = mx(
        &[
            "-c",
            "export MILI_SUBSHELL_TEST=outer; (export MILI_SUBSHELL_TEST=inner; cd /); printf '%s:%s' $MILI_SUBSHELL_TEST $PWD",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("outer:{}", std::env::current_dir().unwrap().display())
    );
}

#[test]
fn numbered_loop_control_unwinds_the_requested_number_of_levels() {
    let output = mx(
        &[
            "-c",
            "for outer in a b; do for inner in 1 2; do printf '%s%s,' $outer $inner; break 2; done; done",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "a1,");

    let output = mx(
        &[
            "-c",
            "for outer in a b; do for inner in 1 2; do printf '%s%s,' $outer $inner; continue 2; done; done",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "a1,b1,");
}

#[test]
fn external_exit_codes_do_not_trigger_internal_loop_control() {
    let output = mx(
        &[
            "-c",
            "for item in one two; do sh -c 'exit 254'; printf x; done",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "xx");
}

#[test]
fn field_splitting_respects_custom_and_empty_ifs() {
    let output = mx(
        &["-c", "export IFS=:; value='a::b:'; printf '<%s>' $value"],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "<a><><b><>");

    let output = mx(
        &["-c", "export IFS=; value='a b'; printf '<%s>' $value"],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "<a b>");
}

#[test]
fn expands_parameter_prefix_and_suffix_pattern_removal() {
    let output = mx(
        &[
            "-c",
            "export MILI_PARAMETER_PATTERN=/usr/local/bin/tool.tar.gz; printf '%s:%s:%s' ${MILI_PARAMETER_PATTERN##*/} ${MILI_PARAMETER_PATTERN%.*} ${MILI_PARAMETER_PATTERN%%.*}",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "tool.tar.gz:/usr/local/bin/tool.tar:/usr/local/bin/tool"
    );
}

#[test]
fn expands_common_parameter_default_and_length_operators() {
    let output = mx(
        &[
            "-c",
            "unset MILI_PARAMETER_TEST; printf '%s:%s:%s' ${MILI_PARAMETER_TEST:-fallback} ${MILI_PARAMETER_TEST:=assigned} ${#MILI_PARAMETER_TEST}",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "fallback:assigned:8"
    );
}

#[test]
fn external_command_words_are_expanded_once() {
    let directory = temp_dir("single-expansion");
    let file = directory.join("side-effect.txt");
    let command = format!(
        "printf '%s' $(printf x >> {}; printf value)",
        file.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "value");
    assert_eq!(fs::read_to_string(&file).unwrap(), "x");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn read_builtin_assigns_fields_and_preserves_raw_backslashes() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mx"))
        .args(["-c", "read first rest; printf '%s:%s' \"$first\" \"$rest\""])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"alpha beta gamma\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "alpha:beta gamma");

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mx"))
        .args(["-c", "read -r line; printf '%s' $line"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"path\\name\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "path\\name");
}

#[test]
fn expands_integer_arithmetic_expressions() {
    let output = mx(
        &[
            "-c",
            "export MILI_ARITHMETIC_VALUE=9; printf '%s:%s' $((2 + 3 * 4)) $((MILI_ARITHMETIC_VALUE / 3))",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "14:3");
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
fn strips_leading_tabs_from_here_document_with_double_less_than_dash() {
    let directory = temp_dir("here-document-tabs");
    let file = directory.join("body.txt");
    let command = format!("cat <<-EOF > {}\n\tfirst\n\tsecond\n\tEOF", file.display());
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "first\nsecond\n");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn stderr_duplication_preserves_left_to_right_order() {
    let dir = temp_dir("redirect-order");
    let file = dir.join("out");
    let script = format!("sh -c 'echo OUT; echo ERR >&2' 2>&1 >{}", file.display());
    let output = mx(&["-c", &script], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ERR\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "OUT\n");
    let script = format!("sh -c 'echo OUT; echo ERR >&2' >{} 2>&1", file.display());
    let output = mx(&["-c", &script], None);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "OUT\nERR\n");
    let script = format!(
        "sh -c 'echo OUT; echo ERR >&2' 2>&1 >{} | cat",
        file.display()
    );
    let output = mx(&["-c", &script], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "ERR\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "OUT\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn merges_stderr_into_redirected_stdout() {
    let directory = temp_dir("stderr-stdout-dup");
    let file = directory.join("combined.txt");
    let command = format!(
        "sh -c 'printf out; printf err >&2' > {} 2>&1",
        file.display()
    );
    let output = mx(&["-c", &command], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "outerr");
    fs::remove_dir_all(directory).unwrap();

    let output = mx(
        &["-c", "sh -c 'printf out; printf err >&2' 2>&1 | tr a-z A-Z"],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "OUTERR");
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
    mx_with_config_and_cwd(args, config, None)
}

fn mx_with_config_and_cwd(
    args: &[&str],
    config: &std::path::Path,
    cwd: Option<&std::path::Path>,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command.args(args).env("MILI_CONFIG_HOME", config);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command.output().expect("MILI command should launch")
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

#[test]
fn installs_external_plugin_manifests_without_executing_plugin_code() {
    let config = temp_dir("plugin-install");
    let source = temp_dir("plugin-source");
    let manifest = r#"[plugin]
id = "sample-tool"
name = "Sample Tool"
version = "1.2.3"
description = "A harmless test plugin"
author = "MILI tests"
api_version = 1
permissions = ["network", "filesystem-read", "filesystem-write", "process-spawn"]
entrypoint = "run.sh"
"#;
    fs::write(source.join("mili-plugin.toml"), manifest).unwrap();
    fs::write(source.join("run.sh"), "#!/bin/sh\necho plugin-sandbox-ok\ngrep -E 'Max cpu time|Max address space|Max open files|Max file size' /proc/self/limits\nif [ -f /workspace/Cargo.toml ]; then echo workspace-visible; else echo workspace-hidden; fi\nif touch /workspace/mili-plugin-probe 2>/dev/null; then echo workspace-write-ok; else echo workspace-write-denied; fi\n").unwrap();
    let marker = config.join("plugin-code-was-executed");
    fs::write(
        source.join("install.sh"),
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();

    let install = mx_with_config(
        &[
            "plugin",
            "install",
            source.to_str().expect("source path should be UTF-8"),
        ],
        &config,
    );
    assert!(
        install.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&install.stdout),
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(
        !marker.exists(),
        "plugin-provided code must never execute during installation"
    );

    let stored_manifest = config.join("mili/plugins/sample-tool/mili-plugin.toml");
    assert_eq!(fs::read_to_string(&stored_manifest).unwrap(), manifest);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(config.join("mili"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(config.join("mili/plugins"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(config.join("mili/plugins/sample-tool"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&stored_manifest).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(config.join("mili/plugins.toml"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    let info = mx_with_config(&["plugin", "info", "sample-tool"], &config);
    assert!(info.status.success());
    let info_text = String::from_utf8_lossy(&info.stdout);
    assert!(info_text.contains("1.2.3"));
    assert!(info_text.contains("network"));
    assert!(info_text.contains("Bubblewrap sandbox (permission-gated)"));

    let permissions = mx_with_config(&["plugin", "permissions", "sample-tool"], &config);
    assert!(permissions.status.success());
    let permission_text = String::from_utf8_lossy(&permissions.stdout);
    assert!(permission_text.contains("Granted: none"));
    assert!(permission_text.contains("filesystem-read"));
    assert!(permission_text.contains("network"));
    assert!(permission_text.contains("process-spawn"));

    let noninteractive_grant =
        mx_with_config(&["plugin", "grant", "sample-tool", "network"], &config);
    assert!(!noninteractive_grant.status.success());
    assert!(String::from_utf8_lossy(&noninteractive_grant.stderr).contains("interactive terminal"));
    let unsupported_grant = mx_with_config(
        &["plugin", "grant", "sample-tool", "process-spawn"],
        &config,
    );
    assert!(!unsupported_grant.status.success());
    assert!(
        String::from_utf8_lossy(&unsupported_grant.stderr).contains("not currently enforceable")
    );

    // A sandbox may not be available on restricted CI hosts. In that case the test
    // still verifies metadata-only installation and the fail-closed runtime path.
    let preflight = mx(&["plugin", "sandbox-check"], None);
    if preflight.status.success() {
        let run = mx_with_config(&["plugin", "run", "sample-tool"], &config);
        assert!(
            run.status.success(),
            "stdout={} stderr={}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        let run_text = String::from_utf8_lossy(&run.stdout);
        assert!(run_text.contains("plugin-sandbox-ok"));
        assert!(run_text.contains("Max cpu time"));
        assert!(run_text.contains("30"));
        assert!(run_text.contains("536870912"));
        assert!(run_text.contains("64"));
        assert!(run_text.contains("workspace-hidden"));
        assert!(run_text.contains("workspace-write-denied"));
        assert!(run_text.contains("Network: isolated"));
        assert!(!config.join("mili-plugin-probe").exists());

        // Simulate an explicitly approved read-only workspace capability.
        let state_path = config.join("mili/plugins.toml");
        let state = fs::read_to_string(&state_path).unwrap();
        fs::write(
            &state_path,
            state.replace(
                "granted_permissions = []",
                "granted_permissions = [\"filesystem-read\"]",
            ),
        )
        .unwrap();
        let workspace = std::env::current_dir().unwrap();
        let read_run =
            mx_with_config_and_cwd(&["plugin", "run", "sample-tool"], &config, Some(&workspace));
        assert!(
            read_run.status.success(),
            "{}",
            String::from_utf8_lossy(&read_run.stderr)
        );
        assert!(String::from_utf8_lossy(&read_run.stdout).contains("workspace-visible"));
        assert!(String::from_utf8_lossy(&read_run.stdout).contains("workspace-write-denied"));
        assert!(
            !workspace.join("mili-plugin-probe").exists(),
            "read-only permission must not permit writes"
        );

        // Upgrade the explicit grant to read/write and verify the bind mount changes.
        let state = fs::read_to_string(&state_path).unwrap();
        fs::write(
            &state_path,
            state.replace("filesystem-read", "filesystem-write"),
        )
        .unwrap();
        let write_run =
            mx_with_config_and_cwd(&["plugin", "run", "sample-tool"], &config, Some(&workspace));
        assert!(
            write_run.status.success(),
            "{}",
            String::from_utf8_lossy(&write_run.stderr)
        );
        assert!(workspace.join("mili-plugin-probe").exists());
        fs::remove_file(workspace.join("mili-plugin-probe")).unwrap();
    } else {
        eprintln!(
            "Skipping Bubblewrap execution assertions: sandbox preflight is unavailable on this host."
        );
        let run = mx_with_config(&["plugin", "run", "sample-tool"], &config);
        assert!(!run.status.success());
        let error = String::from_utf8_lossy(&run.stderr);
        assert!(
            error.contains("Bubblewrap")
                || error.contains("systemd resource scope")
                || error.contains("sandbox"),
            "{error}"
        );
    }
    assert!(!marker.exists());

    let remove = mx_with_config(&["plugin", "remove", "sample-tool"], &config);
    assert!(remove.status.success());
    assert!(!config.join("mili/plugins/sample-tool").exists());

    fs::remove_dir_all(config).unwrap();
    fs::remove_dir_all(source).unwrap();
}

#[test]
fn local_plugin_registry_alias_resolves_to_manifest_source() {
    let config = temp_dir("plugin-registry");
    let source = temp_dir("plugin-registry-source");
    fs::write(
        source.join("mili-plugin.toml"),
        r#"[plugin]
id = "registry-demo"
name = "Registry Demo"
version = "0.1.0"
description = "Local registry test"
author = "MILI tests"
api_version = 1
permissions = []
"#,
    )
    .unwrap();

    let add = mx_with_config(
        &["plugin", "registry", "add", "demo", "github:example/demo"],
        &config,
    );
    assert!(add.status.success());
    // A registry alias is deliberately a GitHub source, so installing it requires
    // a real repository. Local source installation is covered by the test above.
    let list = mx_with_config(&["plugin", "registry", "list"], &config);
    assert!(list.status.success());
    assert!(String::from_utf8_lossy(&list.stdout).contains("demo"));

    fs::remove_dir_all(config).unwrap();
    fs::remove_dir_all(source).unwrap();
}

#[test]
fn plugin_removal_rejects_path_traversal_in_tampered_state() {
    let config = temp_dir("plugin-state-path-traversal");
    let mili = config.join("mili");
    let outside = mili.join("victim");
    fs::create_dir_all(&outside).unwrap();
    let marker = outside.join("keep.txt");
    fs::write(&marker, "must remain").unwrap();
    fs::write(
        mili.join("plugins.toml"),
        r#"installed = []

[[external]]
id = "../victim"
name = "Tampered"
version = "1.0.0"
description = "Invalid stored plugin id"
author = "test"
api_version = 1
source = "local"
requested_permissions = []
granted_permissions = []
"#,
    )
    .unwrap();

    let remove = mx_with_config(&["plugin", "remove", "../victim"], &config);
    assert!(!remove.status.success());
    assert!(
        marker.exists(),
        "plugin removal must not escape its plugin directory"
    );

    fs::remove_dir_all(config).unwrap();
}

#[test]
fn pipeline_builtins_support_redirection() {
    let dir = temp_dir("pipeline-builtin-redirect");
    let output = mx(&["-c", "pwd 2>&1 | cat"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        dir.to_string_lossy()
    );
    let output = mx(&["-c", "pwd | cat > result"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(
        fs::read_to_string(dir.join("result")).unwrap().trim(),
        dir.to_string_lossy()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn standalone_builtin_redirection_restores_descriptors() {
    let dir = temp_dir("builtin-redirect");
    let output = mx(&["-c", "pwd > result; pwd"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        dir.to_string_lossy()
    );
    assert_eq!(
        fs::read_to_string(dir.join("result")).unwrap().trim(),
        dir.to_string_lossy()
    );
    let output = mx(
        &["-c", "read value <<END\nhello\nEND\nprintf '%s' \"$value\""],
        Some(&dir),
    );
    assert!(output.status.success());
    assert_eq!(output.stdout, b"hello");
    let output = mx(&["-c", "cd . > result; pwd"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(fs::read_to_string(dir.join("result")).unwrap(), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        dir.to_string_lossy()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn redirect_only_commands_create_files_and_report_errors() {
    let dir = temp_dir("redirect-only");
    let output = mx(&["-c", "> empty"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(fs::read_to_string(dir.join("empty")).unwrap(), "");
    let output = mx(
        &["-c", r#"VALUE=ok > assigned; printf '%s' "$VALUE""#],
        Some(&dir),
    );
    assert!(output.status.success());
    assert_eq!(output.stdout, b"ok");
    assert!(dir.join("assigned").exists());
    let output = mx(&["-c", "> missing/path"], Some(&dir));
    assert!(!output.status.success());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn assignment_prefixed_builtins_run_as_pipeline_stages() {
    let dir = temp_dir("pipeline-assignment-builtin");
    let output = mx(&["-c", "MILI_TEST=value pwd | cat"], Some(&dir));
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        dir.to_string_lossy()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn redirect_only_pipeline_stages_create_files() {
    let dir = temp_dir("pipeline-redirect-only");
    let output = mx(&["-c", "> first | cat; printf ok | > second"], Some(&dir));
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read_to_string(dir.join("first")).unwrap(), "");
    assert_eq!(fs::read_to_string(dir.join("second")).unwrap(), "");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_without_operands_succeeds_after_failing_background_job() {
    let output = mx(&["-c", "false & wait; printf '%s' $?"], None);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).ends_with('0'));
}

#[test]
fn wait_accepts_job_specs_and_returns_child_status() {
    let output = mx(&["-c", "sh -c 'exit 7' & wait %1; printf '%s' $?"], None);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).ends_with('7'));
    let output = mx(&["-c", "wait %999; printf '%s' $?"], None);
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("127"));
}

#[test]
fn ambiguous_redirects_fail_without_creating_joined_filename() {
    let dir = temp_dir("ambiguous-redirect");
    for command in [
        "TARGET='a b'; pwd > $TARGET",
        "TARGET='a b'; printf x > $TARGET",
    ] {
        let output = mx(&["-c", command], Some(&dir));
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("ambiguous redirect"));
    }
    assert!(!dir.join("a b").exists());
    let output = mx(&["-c", r#"TARGET='a b'; pwd > "$TARGET""#], Some(&dir));
    assert!(output.status.success());
    assert!(dir.join("a b").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn assignment_only_pipeline_stages_do_not_hang_or_modify_parent() {
    let output = mx(
        &[
            "-c",
            r#"printf data | PIPELINE_ONLY=changed; printf '%s' "$PIPELINE_ONLY""#,
        ],
        None,
    );
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn wait_for_background_conditional_list_uses_child_pid() {
    let output = mx(
        &[
            "-c",
            "false && printf unreachable & wait %1; printf '%s' $?",
        ],
        None,
    );
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with('1'),
        "{:?}",
        output
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("no such child"));
}

#[test]
fn wait_reports_actual_stop_signal() {
    let output = mx(
        &[
            "-c",
            "sh -c 'kill -STOP $$' & wait %1; printf '%s' $?; bg %1; wait %1",
        ],
        None,
    );
    assert!(output.status.success(), "{:?}", output);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("147"),
        "{:?}",
        output
    );
}

#[test]
fn wait_job_spec_preserves_exit_status_after_jobs_reaps_child() {
    let output = mx(
        &[
            "-c",
            "sh -c 'exit 9' & sleep 0.05; jobs; wait %1; printf '%s' $?",
        ],
        None,
    );
    assert!(output.status.success(), "{:?}", output);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("[1] done"),
        "{:?}",
        output
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with('9'),
        "{:?}",
        output
    );
}

#[test]
fn pipefail_option_uses_rightmost_nonzero_pipeline_status() {
    let output = mx(&["-c", "false | true; printf '%s' $?"], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "0");

    let output = mx(
        &["-c", "set -o pipefail; false | true; printf '%s' $?"],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1");

    let output = mx(
        &[
            "-c",
            "set -o pipefail; sh -c 'exit 3' | sh -c 'exit 7' | true; printf '%s' $?",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "7");

    let output = mx(
        &[
            "-c",
            "set -o pipefail; set +o pipefail; false | true; printf '%s' $?",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "0");
}

#[test]
fn type_builtin_resolves_builtins_functions_and_external_commands() {
    let output = mx(
        &["-c", "greet() { :; }; type -t cd greet sh; type -a sh"],
        None,
    );
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("builtin\nfunction\nfile\n"));
    assert!(stdout.contains("sh is "));

    let output = mx(&["-c", "type mx_missing_command_for_test"], None);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not found"));

    let output = mx(&["-c", "type"], None);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn kill_builtin_sends_signals_to_jobs_and_processes() {
    let output = mx(
        &["-c", "sleep 10 & kill -TERM %1; wait %1; printf '%s' $?"],
        None,
    );
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("143"));

    let output = mx(&["-c", "kill -l"], None);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("TERM"));

    let output = mx(&["-c", "kill -NOT_A_SIGNAL 123"], None);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn jobs_supports_pid_long_running_and_stopped_filters() {
    let output = mx(
        &[
            "-c",
            "sleep 10 & jobs -p; jobs -l; jobs -r; jobs -s; kill -TERM %1; wait %1",
        ],
        None,
    );
    assert_eq!(
        output.status.code(),
        Some(143),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.lines().count() >= 3, "{stdout}");
    assert!(stdout.contains("pgid="), "{stdout}");

    let output = mx(&["-c", "jobs -r -s"], None);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn command_bypasses_functions_and_builtin_invokes_builtin_directly() {
    let output = mx(
        &[
            "-c",
            "pwd() { printf function; }; pwd; command pwd; builtin pwd; command -v cd",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("function"), "{stdout}");
    assert_eq!(stdout.lines().count(), 3, "{stdout}");
    assert!(stdout.contains("cd is a shell builtin"), "{stdout}");

    let output = mx(&["-c", "command -- echo safe"], None);
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "safe\n");

    let output = mx(&["-c", "builtin mx_not_a_builtin"], None);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn umask_builtin_reads_sets_and_formats_permissions() {
    let output = mx(&["-c", "umask 077; umask; umask -S"], None);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("0077\n"), "{stdout}");
    assert!(stdout.contains("u=rwx,g=,o="), "{stdout}");

    let output = mx(&["-c", "umask 888"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid octal"));

    let output = mx(&["-c", "umask 027; umask -p"], None);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("umask 0027"));
}

#[test]
fn true_false_and_colon_are_status_builtins() {
    let output = mx(
        &[
            "-c",
            "true; printf '%s' $?; false; printf '%s' $?; :; printf '%s' $?",
        ],
        None,
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "010");

    let output = mx(&["-c", "type -t true; type -t false; type -t :"], None);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "builtin\nbuiltin\nbuiltin\n"
    );
}
