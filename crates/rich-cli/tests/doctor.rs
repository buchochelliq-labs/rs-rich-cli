//! Doctor is a read-only diagnostic, including when external programs are configured.
use std::process::Command;

#[test]
fn doctor_json_reports_redirected_capabilities_without_environment_secrets() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--report", "json"])
        .env("NO_COLOR", "1")
        .env("MANPAGER", "missing-pager secret-argument")
        .env("DOCTOR_SECRET_TOKEN", "never-disclose-this")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    // The document on stdout, the envelope on stderr (#964 item 8).
    let envelope: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(envelope["command"], "doctor", "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["terminal"]["stdout_tty"], false);
    assert_eq!(report["terminal"]["no_color"], true);
    assert_eq!(report["terminal"]["color"], "none");
    assert_eq!(report["features"]["art"], cfg!(feature = "art"));
    // Every optional feature is reported, not only the rendering ones.
    for (name, on) in [
        ("record", cfg!(feature = "record")),
        ("interact", cfg!(feature = "interact")),
        ("dylib-plugins", cfg!(feature = "dylib-plugins")),
        ("wasm-plugins", cfg!(feature = "wasm-plugins")),
        ("serve", cfg!(feature = "serve")),
    ] {
        assert_eq!(report["features"][name], on, "{name}");
    }
    assert_eq!(report["config"]["disabled"], true);
    assert_eq!(report["pager"]["source"], "MANPAGER");
    assert_eq!(report["pager"]["program"], "missing-pager");
    assert_eq!(report["pager"]["availability"], "not checked");
    assert!(!text.contains("secret-argument"));
    assert!(!text.contains("never-disclose-this"));
}

/// Doctor lists the registered plugins and the plugin API version, so a user
/// can see which highlighters and renderers are available.
#[test]
fn doctor_lists_registered_plugins() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--report", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["plugins"]["api_version"], 2);
    let builtin = &report["plugins"]["registered"][0];
    assert_eq!(builtin["id"], "rich-ext");
    assert_eq!(builtin["api_version"], 2);
    let capabilities: Vec<&str> = builtin["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(
        capabilities.contains(&"code highlighter \"syntect\""),
        "{capabilities:?}"
    );
    // The Mermaid plugin, where it is built in, registers like any other.
    let mermaid = report["plugins"]["registered"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == "mermaid");
    assert_eq!(mermaid.is_some(), cfg!(feature = "mermaid"), "{report}");
    if let Some(mermaid) = mermaid {
        assert_eq!(
            mermaid["capabilities"][0], "fence renderer \"mermaid\"",
            "{mermaid}"
        );
    }
    assert_eq!(
        report["features"]["mermaid"],
        cfg!(feature = "mermaid"),
        "{report}"
    );

    let text = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.lines()
            .any(|line| line.starts_with("Plugins (API 2): rich-ext ")),
        "{text}"
    );
}

#[test]
fn doctor_validates_selected_config_and_profile() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("settings.toml");
    std::fs::write(&config, "[profiles.preview]\nwidth = 42\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args([
            "--config",
            config.to_str().unwrap(),
            "--profile",
            "preview",
            "doctor",
            "--report",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["config"]["source"], config.to_str().unwrap());
    assert_eq!(report["config"]["profile"], "preview");
    assert_eq!(report["terminal"]["width"], 42);
    std::fs::write(&config, "[broken").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args([
            "doctor",
            "--config",
            config.to_str().unwrap(),
            "--report",
            "json",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let _: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
}

#[test]
fn doctor_as_value_or_trailing_operand_is_not_a_command() {
    for args in [
        vec!["--no-config", "--print", "--", "doctor"],
        vec!["--no-config", "--print", "--title", "doctor", "hello"],
        vec!["--no-config", "--print", "hello", "doctor"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rich"))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(!text.contains("stdout_tty"));
        assert!(!text.contains("Rich doctor"));
    }
}

#[test]
fn doctor_human_reports_inference_and_default_pager_without_starting_it() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--no-color"])
        .env_remove("MANPAGER")
        .env_remove("PAGER")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Rich doctor"));
    assert!(text.contains("inferred"));
    assert!(text.contains("not checked"));
    assert!(!text.contains('\x1b'));
}

#[test]
fn doctor_image_choice_is_validated_without_rendering() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args([
            "doctor",
            "--no-config",
            "--image-mode",
            "braille",
            "--report",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["image"]["requested_mode"], "braille");
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--image-mode", "bogus"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn doctor_color_overrides_match_rendering_precedence() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("settings.toml");
    std::fs::write(&config, "[defaults]\nno_color = false\n").unwrap();
    for flags in [
        vec!["--no-config", "--color"],
        vec!["--config", config.to_str().unwrap()],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rich"))
            .args(["doctor", "--report", "json"])
            .args(&flags)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["terminal"]["no_color"], false, "{flags:?}");
        // Color preference never forces terminal controls into redirected output.
        assert_eq!(report["terminal"]["color"], "none");
    }
    // A rich.toml found in the working directory cannot undo NO_COLOR.
    std::fs::write(
        root.path().join("rich.toml"),
        "[defaults]\nno_color = false\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--report", "json"])
        .current_dir(root.path())
        .env("NO_COLOR", "1")
        .env("HOME", root.path())
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["terminal"]["no_color"], true);
}

/// Doctor reports how micro assets would be drawn (#573), and a pipe gets the
/// text fallback whatever `RICH_MICRO` asks for.
#[test]
fn doctor_reports_the_micro_asset_renderer() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--report", "json"])
        .env("TERM", "xterm-kitty")
        .env("RICH_MICRO", "kitty")
        .env("RICH_CELL_PIXELS", "9x18")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let micro = &report["micro"];
    if cfg!(feature = "art") {
        assert_eq!(micro["mode"], "text", "{micro}");
        assert_eq!(micro["reason"], "stdout is not a terminal");
        assert_eq!(micro["override"], "kitty");
        assert_eq!(micro["cell_pixels"], "9x18");
        assert_eq!(micro["animate"], false);
    } else {
        assert_eq!(micro["mode"], "unavailable");
    }
    let text = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config"])
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Micro assets: "), "{text}");
}

/// Doctor reports only what rendering reads: rich's consoles do not read
/// the `RICH_WIDTH` family, so doctor does not show it as configured
/// (#963 item 6).
#[test]
fn doctor_leaves_out_overrides_rendering_does_not_read() {
    let output = Command::new(env!("CARGO_BIN_EXE_rich"))
        .args(["doctor", "--no-config", "--report", "json"])
        .env("RICH_WIDTH", "33")
        .env("RICH_HEIGHT", "7")
        .env("RICH_COLOR", "truecolor")
        .env("RICH_UNICODE", "0")
        .env("RICH_HYPERLINKS", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    for name in [
        "RICH_WIDTH",
        "RICH_HEIGHT",
        "RICH_COLOR",
        "RICH_UNICODE",
        "RICH_HYPERLINKS",
    ] {
        assert!(!text.contains(name), "{name} reported:\n{text}");
    }
    assert!(!text.contains("\"width\": 33"), "{text}");
}
