use super::*;

const EXAMPLE: &str = include_str!("../../../../config.example.toml");

const ONE: &str = r#"
[profiles.only.capture]
backend = "command"
command = ["cap"]
[profiles.only.input]
backend = "none"
"#;

#[test]
fn the_example_file_parses_and_builds_every_profile() {
    // The example writes its log under /tmp, which a Windows machine does not have: point it at
    // this machine's temp directory (forward slashes read the same in a TOML string).
    let temp = std::env::temp_dir().to_string_lossy().replace('\\', "/");
    let example = EXAMPLE.replace("/tmp/", &format!("{}/", temp.trim_end_matches('/')));
    let config = Config::parse(&example).unwrap();
    assert_eq!(config.profiles.len(), 5);
    for (name, profile) in &config.profiles {
        profile.build().unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let (name, profile) = config.profile(None).unwrap();
    assert_eq!(name, "windows-from-wsl");
    assert_eq!(profile.max_long_edge, Some(1568));
}

#[test]
fn profile_selection_order() {
    let config = Config::parse(EXAMPLE).unwrap();
    assert_eq!(config.profile(Some("look-only")).unwrap().0, "look-only");

    let err = config.profile(Some("nope")).unwrap_err();
    assert!(
        err.contains("nope") && err.contains("look-only") && err.contains("windows-from-wsl"),
        "{err}"
    );
}

#[test]
fn a_single_profile_needs_no_default() {
    let config = Config::parse(ONE).unwrap();
    assert_eq!(config.profile(None).unwrap().0, "only");
}

#[test]
fn several_profiles_without_a_default_must_be_chosen() {
    let two = format!(
        "{ONE}\n[profiles.other.capture]\nbackend = \"command\"\ncommand = [\"cap\"]\n[profiles.other.input]\nbackend = \"none\"\n"
    );
    let config = Config::parse(&two).unwrap();
    let err = config.profile(None).unwrap_err();
    assert!(
        err.contains("--profile") && err.contains("only, other"),
        "{err}"
    );
}

#[test]
fn an_empty_configuration_says_so() {
    let err = Config::parse("").unwrap().profile(None).unwrap_err();
    assert!(err.contains("no profile"), "{err}");
    let err = Config::parse("default_profile = \"x\"")
        .unwrap()
        .profile(None)
        .unwrap_err();
    assert!(err.contains("no profiles"), "{err}");
}

#[test]
fn typos_are_errors_not_silent_defaults() {
    for bad in [
        "default_profil = \"x\"",
        "[profiles.p]\nmax_long_edg = 5\n[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"none\"",
        "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\ncomand=[\"x\"]\n[profiles.p.input]\nbackend=\"none\"",
        "[profiles.p.capture]\nbackend=\"magic\"\n[profiles.p.input]\nbackend=\"none\"",
        "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"sendinput\"\n",
    ] {
        assert!(Config::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn invalid_values_are_reported_when_building() {
    let build = |capture: &str, input: &str, extra: &str| {
        let text = format!(
            "[profiles.p]\n{extra}\n[profiles.p.capture]\n{capture}\n[profiles.p.input]\n{input}"
        );
        Config::parse(&text)
            .unwrap()
            .profile(None)
            .unwrap()
            .1
            .build()
            .err()
    };
    let ok = "backend=\"command\"\ncommand=[\"c\"]";
    let none = "backend=\"none\"";
    assert!(build(ok, none, "").is_none());
    assert!(build("backend=\"command\"\ncommand=[]", none, "")
        .unwrap()
        .contains("capture"));
    assert!(build("backend=\"command\"\ncommand=[\"\"]", none, "").is_some());
    assert!(build(
        "backend=\"command\"\ncommand=[\"c\"]\nlist_command=[]",
        none,
        ""
    )
    .unwrap()
    .contains("list_command"));
    assert!(build(
        "backend=\"command\"\ncommand=[\"c\"]\ntimeout_secs=0",
        none,
        ""
    )
    .unwrap()
    .contains("timeout_secs"));
    assert!(build(
        "backend=\"command\"\ncommand=[\"c\"]\ntimeout_secs=-1",
        none,
        ""
    )
    .is_some());
    assert!(build(ok, "backend=\"sendinput\"\ncommand=[]", "")
        .unwrap()
        .contains("input"));
    assert!(build(ok, none, "max_long_edge = 0")
        .unwrap()
        .contains("max_long_edge"));
}

#[test]
fn the_default_path_follows_xdg_then_home_then_appdata() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    let suffix = "hid-computer-use-mcp/config.toml";
    assert_eq!(
        default_config_path(env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")])),
        Some(PathBuf::from("/x").join(suffix))
    );
    assert_eq!(
        default_config_path(env(&[("HOME", "/h")])),
        Some(PathBuf::from("/h/.config").join(suffix))
    );
    assert_eq!(
        default_config_path(env(&[("XDG_CONFIG_HOME", ""), ("APPDATA", "C:/a")])),
        Some(PathBuf::from("C:/a").join(suffix))
    );
    assert_eq!(default_config_path(env(&[])), None);
}

#[test]
fn a_missing_file_names_the_path() {
    let err = Config::load(Path::new("/nonexistent/config.toml")).unwrap_err();
    assert!(err.contains("/nonexistent/config.toml"), "{err}");
}

/// A whole profile end to end: real child processes stand in for capture.exe and input.exe.
#[cfg(unix)]
#[tokio::test]
async fn a_profile_drives_real_helper_processes() {
    use std::os::unix::fs::PermissionsExt;

    use rmcp::{model::CallToolRequestParams, ServiceExt};
    use serde_json::json;

    let dir = std::env::temp_dir().join(format!("cu-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("shot.png");
    image::RgbaImage::from_pixel(1920, 1080, image::Rgba([9, 9, 9, 255]))
        .save(&png)
        .unwrap();
    let list = dir.join("list.json");
    std::fs::write(
        &list,
        r#"[{"index":0,"name":"M","x":0,"y":0,"width":1920,"height":1080,"scale_factor":1,"primary":true}]"#,
    )
    .unwrap();
    let log = dir.join("input.log");
    let input = dir.join("input.sh");
    std::fs::write(
        &input,
        format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&input, std::fs::Permissions::from_mode(0o755)).unwrap();

    let text = format!(
        "[profiles.t.capture]\nbackend=\"command\"\ncommand=[\"cat\", {png:?}]\nlist_command=[\"cat\", {list:?}]\n[profiles.t.input]\nbackend=\"sendinput\"\ncommand=[{input:?}]\n"
    );
    let server = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .unwrap();

    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap()
    });
    let client = ().serve(client_io).await.unwrap();
    let call = |tool: &'static str, args: serde_json::Value| {
        let client = &client;
        async move {
            client
                .call_tool(
                    CallToolRequestParams::new(tool)
                        .with_arguments(args.as_object().unwrap().clone()),
                )
                .await
                .unwrap()
        }
    };

    assert_eq!(call("screenshot", json!({})).await.is_error, Some(false));
    let click = call("click", json!({"x": 784, "y": 441})).await;
    assert_eq!(click.is_error, Some(false), "{click:?}");
    call("key", json!({"combo": "Ctrl+C"})).await;

    let logged = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = logged.lines().collect();
    assert!(lines[0].starts_with("move 9"), "{logged}"); // ~ the middle of 1920x1080
    assert_eq!(lines[1], "click --button left --count 1");
    assert_eq!(lines[2], "key -- ctrl+c");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_hid_serial_backend_is_configured_and_reaches_what_hid_space_says() {
    use computer_use_core::HidSpace;
    let build = |extra: &str| {
        let text = format!(
            "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"hid_serial\"\nport=\"/dev/ttyACM0\"\n{extra}"
        );
        Config::parse(&text).map(|c| c.profile(None).unwrap().1.build())
    };
    // building does not open the port; that happens on first use
    assert!(build("").unwrap().is_ok());
    assert!(build("hid_space = \"virtual_desktop\"").unwrap().is_ok());
    assert!(build("hid_space = \"logical_desktop\"").unwrap().is_ok());
    assert!(build("hid_space = { monitor = 1 }").unwrap().is_ok());
    assert!(build("hid_space = \"everywhere\"").is_err());
    assert!(build("hid_spac = \"primary\"").is_err());
    assert!(build("timeout_secs = 0").unwrap().is_err());
    let empty_port = "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"hid_serial\"\nport=\"\"";
    assert!(Config::parse(empty_port)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .is_err());

    assert_eq!(
        HidSpace::from(HidSpaceConfig::Monitor(2)),
        HidSpace::Monitor(2)
    );
}

// ---- safety section ----------------------------------------------------------------

fn profile_with(extra: &str) -> std::result::Result<crate::ComputerUse, String> {
    let text = format!(
        "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"none\"\n{extra}"
    );
    Config::parse(&text)?.profile(None)?.1.build()
}

#[test]
fn safety_is_optional_and_every_key_is_optional() {
    assert!(profile_with("").is_ok());
    assert!(profile_with("[profiles.p.safety]\n").is_ok());
    assert!(profile_with("[profiles.p.safety]\nmax_per_second = 5\n").is_ok());
}

#[test]
fn the_safety_defaults_are_on() {
    let config = Config::parse(ONE).unwrap();
    let policy = config.profile(None).unwrap().1.safety.policy().unwrap();
    assert_eq!(policy, crate::safety::SafetyPolicy::default());
    assert!(
        policy.blocked_keys.is_empty(),
        "nothing is refused outright by default"
    );
    assert_eq!(
        config
            .profile(None)
            .unwrap()
            .1
            .safety
            .confirm_keys()
            .unwrap()
            .len(),
        5
    );
    assert!(policy.max_per_second > 0 && policy.max_per_minute > 0);
}

#[test]
fn safety_settings_override_only_what_they_name() {
    let text = format!(
        "{ONE}\n[profiles.only.safety]\nmax_per_second = 3\nlog_text = true\nblocked_keys = [\"ctrl+w\"]\nstop_file = \"/tmp/stop\"\nlog = \"/tmp/ops.jsonl\"\n"
    );
    let policy = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .safety
        .policy()
        .unwrap();
    assert_eq!(policy.max_per_second, 3);
    assert_eq!(
        policy.max_per_minute,
        crate::safety::DEFAULT_MAX_PER_MINUTE,
        "left alone"
    );
    assert!(policy.log_text);
    assert_eq!(policy.blocked_keys, vec!["ctrl+w".parse().unwrap()]);
    assert_eq!(
        policy.stop_file.as_deref(),
        Some(std::path::Path::new("/tmp/stop"))
    );
    assert_eq!(
        policy.log.as_deref(),
        Some(std::path::Path::new("/tmp/ops.jsonl"))
    );
}

#[test]
fn an_empty_blocked_list_and_zero_limits_switch_the_guards_off() {
    let text = format!(
        "{ONE}\n[profiles.only.safety]\nblocked_keys = []\nmax_per_second = 0\nmax_per_minute = 0\n"
    );
    let policy = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .safety
        .policy()
        .unwrap();
    assert!(policy.blocked_keys.is_empty());
    assert_eq!((policy.max_per_second, policy.max_per_minute), (0, 0));
}

#[test]
fn safety_typos_and_bad_keys_are_errors() {
    assert!(Config::parse(&format!("{ONE}\n[profiles.only.safety]\nmax_per_sec = 1\n")).is_err());
    assert!(Config::parse(&format!(
        "{ONE}\n[profiles.only.safety]\nmax_per_second = -1\n"
    ))
    .is_err());
    let err = profile_with("[profiles.p.safety]\nblocked_keys = [\"ctrl+banana\"]\n")
        .err()
        .unwrap();
    assert!(
        err.contains("safety") && err.contains("ctrl+banana"),
        "{err}"
    );
}

#[test]
fn a_log_that_cannot_be_opened_is_a_build_error() {
    let err = profile_with("[profiles.p.safety]\nlog = \"/nonexistent-dir/ops.jsonl\"\n")
        .err()
        .unwrap();
    assert!(err.contains("operation log"), "{err}");
}

#[test]
fn the_keyboard_layout_is_configurable_and_defaults_to_us() {
    let build = |extra: &str| {
        let text = format!(
            "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"hid_serial\"\nport=\"/dev/ttyACM0\"\n{extra}"
        );
        Config::parse(&text).map(|c| c.profile(None).unwrap().1.build())
    };
    assert!(build("").unwrap().is_ok(), "no layout: US");
    assert!(build("layout = \"us\"").unwrap().is_ok());
    assert!(build("layout = \"jis\"").unwrap().is_ok());
    assert!(
        build("layout = \"dvorak\"").is_err(),
        "an unknown layout is an error"
    );
    assert!(build("layuot = \"jis\"").is_err(), "a typo is an error");
    assert_eq!(
        hid_serial::Layout::from(LayoutConfig::Jis),
        hid_serial::Layout::Jis
    );
    assert_eq!(
        hid_serial::Layout::from(LayoutConfig::Us),
        hid_serial::Layout::Us
    );
}

#[test]
fn allow_windows_is_configured_and_needs_a_way_to_see_the_window() {
    let err = profile_with("[profiles.p.safety]\nallow_windows = [{ exe = \"notepad.exe\" }]\n")
        .err()
        .unwrap();
    assert!(err.contains("window_command"), "{err}");
    assert!(profile_with(
        "[profiles.p.safety]\nallow_windows = [{ exe = \"notepad.exe\" }]\nwindow_command = [\"fg\"]\n"
    )
    .is_ok());
}

#[test]
fn the_sendinput_command_also_finds_the_window() {
    let text = "[profiles.p.capture]\nbackend=\"command\"\ncommand=[\"c\"]\n[profiles.p.input]\nbackend=\"sendinput\"\ncommand=[\"input.exe\"]\n[profiles.p.safety]\nallow_windows = [{ title = \"Untitled\" }]\n";
    assert!(Config::parse(text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .is_ok());
}

#[test]
fn an_empty_allow_entry_is_refused_because_it_would_allow_everything() {
    for entry in ["{}", "{ exe = \"\" }", "{ title = \"  \" }"] {
        let err = profile_with(&format!(
            "[profiles.p.safety]\nallow_windows = [{entry}]\nwindow_command = [\"fg\"]\n"
        ))
        .err()
        .unwrap();
        assert!(err.contains("allow_windows[0]"), "{entry}: {err}");
    }
}

#[test]
fn session_backends_are_configured_and_do_not_start_the_helper_when_built() {
    let text = "[profiles.p.capture]\nbackend=\"session\"\ncommand=[\"/nonexistent/capture-portal\"]\ntimeout_secs=5\nstart_timeout_secs=60\n[profiles.p.input]\nbackend=\"session\"\ncommand=[\"/nonexistent/input-portal\"]\n";
    assert!(Config::parse(text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .is_ok());
    for bad in [
        "start_timeout_secs=0",
        "start_timeout_secs=-1",
        "timeout_secs=0",
    ] {
        let text = format!(
            "[profiles.p.capture]\nbackend=\"session\"\ncommand=[\"c\"]\n{bad}\n[profiles.p.input]\nbackend=\"none\"\n"
        );
        let err = Config::parse(&text)
            .unwrap()
            .profile(None)
            .unwrap()
            .1
            .build()
            .err()
            .unwrap();
        assert!(err.contains("must be positive"), "{bad}: {err}");
    }
    let text = "[profiles.p.capture]\nbackend=\"session\"\ncommand=[]\n[profiles.p.input]\nbackend=\"none\"\n";
    assert!(Config::parse(text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .is_err());
}

#[test]
fn input_alternatives_build_next_to_the_default() {
    let text = format!(
        "{ONE}\n[profiles.only.input_alternatives.hid]\nbackend = \"hid_serial\"\nport = \"COM5\"\nlayout = \"jis\"\n"
    );
    let server = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .unwrap();
    assert!(server.instructions_for_tests().contains("hid"));
}

#[test]
fn an_alternative_cannot_be_called_default_and_a_bad_one_names_itself() {
    let text = format!("{ONE}\n[profiles.only.input_alternatives.default]\nbackend = \"none\"\n");
    let err = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .err()
        .unwrap();
    assert!(err.contains("default"), "{err}");
    let text = format!(
        "{ONE}\n[profiles.only.input_alternatives.hid]\nbackend = \"hid_serial\"\nport = \"\"\n"
    );
    let err = Config::parse(&text)
        .unwrap()
        .profile(None)
        .unwrap()
        .1
        .build()
        .err()
        .unwrap();
    assert!(err.contains("input_alternatives.hid"), "{err}");
}

#[test]
fn ime_state_is_readable_with_the_sendinput_helper_or_an_ime_command() {
    let instructions = |toml: &str| {
        let config = Config::parse(toml).unwrap();
        let (_, profile) = config.profile(None).unwrap();
        profile.build().unwrap().instructions_for_tests()
    };
    // the sendinput helper reads it by default (`input.exe ime`)
    let sendinput = r#"
[profiles.p.capture]
backend = "command"
command = ["cap"]
[profiles.p.input]
backend = "sendinput"
command = ["/x/input.exe"]
"#;
    assert!(instructions(sendinput).contains("ime_state"));
    // another input backend has no way to, unless the profile says how
    assert!(!instructions(ONE).contains("ime_state"));
    let told = format!("[profiles.only]\nime_command = [\"/x/input.exe\", \"ime\"]\n{ONE}");
    assert!(instructions(&told).contains("ime_state"));
}

#[test]
fn an_empty_ime_command_is_a_build_error() {
    let bad = format!("[profiles.only]\nime_command = []\n{ONE}");
    let config = Config::parse(&bad).unwrap();
    let (_, profile) = config.profile(None).unwrap();
    let error = profile.build().err().expect("an error");
    assert!(error.contains("ime_command"), "{error}");
}

#[test]
fn ui_tree_is_readable_only_when_the_profile_names_an_accessibility_command() {
    let instructions = |toml: &str| {
        let config = Config::parse(toml).unwrap();
        let (_, profile) = config.profile(None).unwrap();
        profile.build().unwrap().instructions_for_tests()
    };
    assert!(!instructions(ONE).contains("ui_tree"));
    let told = format!("[profiles.only]\naccessibility_command = [\"/x/a11y\", \"tree\"]\n{ONE}");
    assert!(instructions(&told).contains("ui_tree"));
}

#[test]
fn an_empty_accessibility_command_is_a_build_error() {
    let bad = format!("[profiles.only]\naccessibility_command = []\n{ONE}");
    let config = Config::parse(&bad).unwrap();
    let (_, profile) = config.profile(None).unwrap();
    let error = profile.build().err().expect("an error");
    assert!(error.contains("accessibility_command"), "{error}");
}

#[test]
fn list_windows_is_readable_with_the_sendinput_helper_or_a_window_list_command() {
    let instructions = |toml: &str| {
        let config = Config::parse(toml).unwrap();
        let (_, profile) = config.profile(None).unwrap();
        profile.build().unwrap().instructions_for_tests()
    };
    let sendinput = r#"
[profiles.p.capture]
backend = "command"
command = ["cap"]
[profiles.p.input]
backend = "sendinput"
command = ["/x/input.exe"]
"#;
    assert!(instructions(sendinput).contains("list_windows"));
    assert!(!instructions(ONE).contains("list_windows"));
    let told =
        format!("[profiles.only]\nwindow_list_command = [\"/x/input.exe\", \"windows\"]\n{ONE}");
    assert!(instructions(&told).contains("list_windows"));
}

#[test]
fn an_empty_window_list_command_is_a_build_error() {
    let bad = format!("[profiles.only]\nwindow_list_command = []\n{ONE}");
    let config = Config::parse(&bad).unwrap();
    let (_, profile) = config.profile(None).unwrap();
    let error = profile.build().err().expect("an error");
    assert!(error.contains("window_list_command"), "{error}");
}
