//! Read-only CLI diagnostics. Capability heuristics never probe the terminal.
use super::*;
use rich_ext::capabilities::{
    Capabilities, CapabilityReport, ColorDepth, Overrides, Report, SystemEnvironment,
};

/// Whether the command line is `rich doctor …` (not `rich -p doctor`).
pub(super) fn requested(args: &[String]) -> bool {
    subcommand_word(args) == Some("doctor")
}

pub(super) fn dispatch(args: &[String]) -> ExitCode {
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help")
    {
        let no_color = cli_spec::no_color_requested(args);
        if let Some(help) = cli_spec::subcommand_help(&["doctor"], no_color) {
            authoring::out(&format!("{help}\n"));
        }
        return ExitCode::SUCCESS;
    }
    // Consume values before interpreting report flags, even option-looking values.
    let mut json = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if VALUE_OPTIONS.contains(&arg.as_str()) {
            let value = iter.next();
            if arg == "--report" {
                json = value.map(String::as_str) == Some("json");
            }
        }
    }
    match report(args) {
        Ok((report, capabilities, no_color)) => {
            // Written as one piece, and a closed pipe (`rich doctor | head`)
            // is not a panic.
            let mut text = String::new();
            if json {
                text.push_str(&serde_json::to_string_pretty(&report).expect("diagnostic JSON"));
                text.push('\n');
            } else {
                let lines = [
                    format!(
                        "Rich doctor — {} {}",
                        env!("CARGO_PKG_NAME"),
                        env!("CARGO_PKG_VERSION")
                    ),
                    format!("Build features: {}", report["features"]),
                    format!(
                        "Plugins (API {}): {}",
                        report["plugins"]["api_version"],
                        report["plugins"]["registered"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|plugin| format!(
                                "{} {} ({})",
                                plugin["id"].as_str().unwrap_or_default(),
                                plugin["version"].as_str().unwrap_or_default(),
                                plugin["capabilities"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|c| c.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                    marketplace_line(&report["marketplace"]["trust_root"]),
                    format!(
                        "Code highlighter: {} (theme {}); compiled in: {}",
                        report["code_highlighters"]["active"]["name"]
                            .as_str()
                            .unwrap_or_default(),
                        report["code_highlighters"]["active"]["theme"]
                            .as_str()
                            .unwrap_or_default(),
                        report["code_highlighters"]["available"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|h| h["name"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ) + &report["code_highlighters"]["active"]["error"]
                        .as_str()
                        .map(|error| format!("\n  Not usable: {error}"))
                        .unwrap_or_default(),
                    format!(
                        "Terminal: stdout TTY={}, {}×{} cells, colour={} ({}); NO_COLOR={}",
                        report["terminal"]["stdout_tty"],
                        report["terminal"]["width"],
                        report["terminal"]["height"],
                        report["terminal"]["color"].as_str().unwrap(),
                        report["terminal"]["provenance"]["color_system"]
                            .as_str()
                            .unwrap(),
                        report["terminal"]["no_color"]
                    ),
                    format!(
                        "Image backend: {}; Sixel support={} (inferred, no probe)",
                        report["image"]["selected_mode"].as_str().unwrap(),
                        report["image"]["sixel_inferred"]
                    ),
                    format!(
                        "Micro assets: {} ({}); cell size {}; animation {}",
                        report["micro"]["mode"].as_str().unwrap_or_default(),
                        report["micro"]["reason"].as_str().unwrap_or_default(),
                        report["micro"]["cell_pixels"]
                            .as_str()
                            .map(|cell| format!("{cell} px"))
                            .unwrap_or_else(|| "unknown (8x16 assumed)".into()),
                        if report["micro"]["animate"].as_bool() == Some(true) {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                    format!(
                        "Configuration: source={}, profile={}, disabled={}",
                        report["config"]["source"],
                        report["config"]["profile"],
                        report["config"]["disabled"]
                    ),
                    format!(
                        "Pager: {} from {}; availability not checked; never launched",
                        report["pager"]["program"].as_str().unwrap(),
                        report["pager"]["source"].as_str().unwrap()
                    ),
                    String::new(),
                ];
                for line in lines {
                    text.push_str(&line);
                    text.push('\n');
                }
                let console = crate::console_builder().no_color(no_color).build();
                text.push_str(&console.render_to_string(&CapabilityReport::new(&capabilities)));
                text.push('\n');
            }
            authoring::out(&text);
            ExitCode::SUCCESS
        }
        Err(message) => emit_error(json, ExitClass::Usage, &format!("doctor: {message}")),
    }
}

/// The marketplace trust root `rich plugin` would use, in one line: the
/// official keys, or a keys file from `RICH_MARKETPLACE_KEYS`, said plainly.
fn marketplace_line(root: &serde_json::Value) -> String {
    let main_key = root["main_key"].as_str().unwrap_or_default();
    match root["source"].as_str() {
        Some("official") => {
            format!("Marketplace trust root: the official keys (main key {main_key})")
        }
        source => {
            let source = source.unwrap_or_default();
            let path = controls::shown(root["path"].as_str().unwrap_or_default());
            match root["error"].as_str() {
                Some(error) => format!(
                    "Marketplace trust root: {path} from {source}, which does not read: {}",
                    controls::shown(error)
                ),
                None if root["official"].as_bool() == Some(true) => format!(
                    "Marketplace trust root: {path} from {source}, the official keys (main key \
                     {main_key})"
                ),
                None => format!(
                    "Marketplace trust root: {path} from {source} (main key {main_key}), not the \
                     official keys: `rich plugin` trusts what it signs"
                ),
            }
        }
    }
}

/// The doctor report, the shared capability detection behind it, and whether
/// colour is off.
fn report(args: &[String]) -> Result<(serde_json::Value, Report, bool), String> {
    let mut inspect_args = vec!["config".into(), "show".into()];
    let mut command_seen = false;
    let mut image_mode = "auto".to_owned();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "doctor" if !command_seen => command_seen = true,
            "--config" | "--profile" | "--width" | "-w" | "--height" | "--highlighter"
            | "--code-theme" => {
                inspect_args.push(arg.clone());
                inspect_args.push(
                    iter.next()
                        .ok_or_else(|| format!("{arg} requires a value"))?
                        .clone(),
                );
            }
            "--image-mode" => {
                let value = iter.next().ok_or("--image-mode requires a value")?;
                let parsed = value.parse::<ImageMode>()?;
                image_mode = format!("{parsed:?}").to_lowercase();
            }
            "--report" => {
                if iter.next().map(String::as_str) != Some("json") {
                    return Err("--report requires json".into());
                }
            }
            "--no-config" | "--no-color" | "--color" | "--pager" | "--no-pager"
            | "--auto-pager" | "--no-auto-pager" => inspect_args.push(arg.clone()),
            _ => {
                return Err(format!(
                    "unexpected argument {arg:?}; use doctor [--report json] [--config PATH] [--profile NAME] [--highlighter NAME] [--code-theme NAME] [--no-config] [--no-color]"
                ));
            }
        }
    }
    let config = config::inspect(&inspect_args, &ConfigRoots::default())?
        .ok_or("could not inspect configuration")?;
    let config: serde_json::Value = serde_json::from_str(&config).map_err(|e| e.to_string())?;
    let settings = &config["settings"];
    let no_color = settings["no_color"]
        .as_bool()
        .unwrap_or_else(|| std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()));
    let mut builder = crate::console_builder().no_color(no_color);
    if let Some(width) = settings["width"].as_u64().filter(|value| *value > 0) {
        builder = builder.width(width as usize);
    }
    if let Some(height) = settings["height"].as_u64().filter(|value| *value > 0) {
        builder = builder.height(height as usize);
    }
    let console = builder.build();
    let resolved = render_target::observe(
        &console,
        &Overrides::default()
            .width(settings["width"].as_u64().map(|v| v as usize))
            .height(settings["height"].as_u64().map(|v| v as usize))
            .color(
                (settings["no_color"].is_boolean()
                    || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()))
                .then(|| {
                    ColorDepth::from_color_system(
                        console.color_system().filter(|_| !console.no_color()),
                    )
                }),
            ),
    );
    let provenance: serde_json::Map<String, serde_json::Value> =
        render_target::provenance(&resolved)
            .into_iter()
            .map(|(key, origin)| (key.to_owned(), serde_json::Value::String(origin.into())))
            .collect();
    let color = if no_color {
        "none".into()
    } else {
        console
            .color_system()
            .map(|value| format!("{value:?}").to_lowercase())
            .unwrap_or_else(|| "none".into())
    };
    // The shared detection (rich_ext::capabilities), the same API library
    // users call; config width, height and no_color are its overrides.
    let capabilities = Capabilities::detect_with(
        &SystemEnvironment,
        &Overrides::default()
            .width(settings["width"].as_u64().map(|v| v as usize))
            .height(settings["height"].as_u64().map(|v| v as usize))
            .color(no_color.then_some(ColorDepth::None)),
    );
    let mut capabilities = capabilities;
    if no_color {
        capabilities.color.reason = "--no-color, a non-empty NO_COLOR or config no_color".into();
    }
    let sixel = cfg!(feature = "art") && capabilities.sixel.value;
    let requested_mode = image_mode.as_str();
    let selected_mode = if !cfg!(feature = "art") {
        "unavailable"
    } else if requested_mode != "auto" {
        requested_mode
    } else if color == "none" {
        "ascii"
    } else if console.is_terminal()
        && capabilities.graphics.value == rich_ext::capabilities::Graphics::Kitty
    {
        "kitty"
    } else if console.is_terminal()
        && capabilities.graphics.value == rich_ext::capabilities::Graphics::Iterm
    {
        "iterm"
    } else if console.is_terminal() && sixel {
        "sixel"
    } else {
        "blocks"
    };
    // Match SystemPager's selection order, omitting its arguments: these can
    // carry private data and are unnecessary to identify the chosen program.
    let (pager_source, pager_program) = ["MANPAGER", "PAGER"]
        .iter()
        .find_map(|name| {
            std::env::var(name).ok().and_then(|value| {
                value
                    .split_whitespace()
                    .next()
                    .map(|program| ((*name).to_owned(), program.to_owned()))
            })
        })
        .unwrap_or_else(|| {
            (
                "platform default".into(),
                if cfg!(windows) { "more.com" } else { "less" }.into(),
            )
        });
    let pager_eligible = std::io::stdin().is_terminal()
        && console.is_terminal()
        && !matches!(
            std::env::var("TERM").unwrap_or_default().as_str(),
            "dumb" | "emacs"
        );
    let micro = micro_report(&capabilities);
    let capabilities_json = serde_json::to_value(&capabilities).map_err(|e| e.to_string())?;
    let registry = super::plugin_registry(super::MermaidBackend::Text);
    let plugins: Vec<serde_json::Value> = registry
        .plugins()
        .iter()
        .map(|plugin| {
            serde_json::json!({
                "id": plugin.metadata.id,
                "name": plugin.metadata.name,
                "version": plugin.metadata.version,
                "api_version": plugin.metadata.api_version,
                "capabilities": plugin
                    .capabilities
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    // The engines compiled in, and the one `highlighter` / `code_theme` (from
    // config or the command line) select; an unknown choice is reported.
    // Reported, not fatal: doctor is where the error message sends the user
    // to find the valid names.
    let active_name = settings["highlighter"].as_str().unwrap_or("syntect");
    let choice_error = super::code_highlighting(
        settings["highlighter"].as_str(),
        settings["code_theme"].as_str(),
    )
    .err();
    let available: Vec<serde_json::Value> = registry
        .code_highlighter_names()
        .into_iter()
        .filter_map(|name| {
            let engine = registry.code_highlighter(name)?;
            Some(serde_json::json!({
                "name": name,
                "default_theme": engine.default_theme(),
                "themes": engine.themes(),
            }))
        })
        .collect();
    let active_theme = settings["code_theme"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| {
            registry
                .code_highlighter(active_name)
                .map(|engine| engine.default_theme().to_string())
                .unwrap_or_default()
        });
    let json = serde_json::json!({
        "package": {"name": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION")},
        "features": {"art": cfg!(feature="art"), "fetch": cfg!(feature="fetch"), "syntax-cache": cfg!(feature="syntax-cache"), "onig": cfg!(feature="onig"), "json-escape-safe": cfg!(feature="json-escape-safe"), "mermaid": cfg!(feature="mermaid"), "mmdc": cfg!(feature="mmdc"), "lumis": cfg!(feature="lumis"), "record": cfg!(feature="record"), "interact": cfg!(feature="interact"), "dylib-plugins": cfg!(feature="dylib-plugins"), "wasm-plugins": cfg!(feature="wasm-plugins"), "serve": cfg!(feature="serve")},
        "terminal": {"stdout_tty": console.is_terminal(), "width": console.width(), "height": console.height(), "color": color, "no_color": no_color, "detection": "local terminal and environment; no probe", "provenance": provenance},
        "image": {"requested_mode": requested_mode, "selected_mode": selected_mode, "sixel_inferred": sixel, "graphics_inferred": capabilities.graphics.value.name(), "detection": "inferred from environment; no probe"},
        "micro": micro,
        "config": {"source": config["source"], "profile": config["profile"], "disabled": config["disabled"]},
        "pager": {"source": pager_source, "program": pager_program, "availability": "not checked", "terminal_eligible": pager_eligible, "explicit": settings["pager"].as_bool().unwrap_or(false), "automatic": settings["auto_pager"].as_bool().unwrap_or(false)},
        "plugins": {"api_version": rich_ext::plugin::PLUGIN_API_VERSION, "registered": plugins},
        "marketplace": {"trust_root": super::marketplace::trust_root_report()},
        "code_highlighters": {"available": available, "active": {"name": active_name, "theme": active_theme, "error": choice_error}},
        "capabilities": capabilities_json
    });
    Ok((json, capabilities, no_color))
}

/// How micro assets would be drawn here (rich-micro's selection: Kitty,
/// iTerm2, Sixel, blocks, then text), from the same capability report. The
/// cell size comes from the environment and the window size only: doctor
/// never sends the `CSI 16 t` query.
#[cfg(feature = "art")]
fn micro_report(capabilities: &Report) -> serde_json::Value {
    let environment =
        rich_ext::graphics::GraphicsEnvironment::from_report(capabilities, &SystemEnvironment);
    let selection = rich_micro::select(&environment, &SystemEnvironment);
    serde_json::json!({
        "mode": selection.mode.name(),
        "reason": selection.reason,
        "override": std::env::var("RICH_MICRO").ok().filter(|v| !v.is_empty()),
        "warning": selection.warning,
        "cell_pixels": environment.cell_pixels.value.map(|cell| cell.to_string()),
        "cell_pixels_reason": environment.cell_pixels.reason,
        "animate": selection.animate,
        "detection": "environment and window size; no probe",
    })
}

#[cfg(not(feature = "art"))]
fn micro_report(_capabilities: &Report) -> serde_json::Value {
    serde_json::json!({
        "mode": "unavailable",
        "reason": "built without the art feature",
        "override": null,
        "warning": null,
        "cell_pixels": null,
        "cell_pixels_reason": "",
        "animate": false,
        "detection": "environment and window size; no probe",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_obeys_option_values_and_first_operand() {
        for (args, expected) in [
            (vec!["doctor"], true),
            (vec!["--config", "settings.toml", "doctor"], true),
            (vec!["--title", "doctor", "hello"], false),
            (vec!["hello", "doctor"], false),
            (vec!["--", "doctor"], false),
            (vec!["--demo-section", "doctor"], false),
            (vec!["--title", "--", "doctor"], true),
        ] {
            let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(requested(&args), expected, "{args:?}");
        }
    }
}
