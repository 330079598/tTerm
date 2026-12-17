//! Builds one disposable numbered instance for the first-screen capture.
//!
//! The instance lives under the capture's own base directory. It holds a
//! synthetic configuration, four synthetic saved SSH profiles and their
//! groups, a fixed window size and a native fixture process that prints fixed
//! bytes.
//! Nothing here reads a user's configuration, database, keychain or network.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use tterm_core::config::AppConfig;
use tterm_core::db::Database;
use tterm_core::db::meta;
use tterm_core::profiles::groups::replace_groups;
use tterm_core::profiles::storage::replace_profiles;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

const IDENTIFIER: &str = "com.stone.tTerm.gpui-dev";
/// The command-line mode that makes the capture binary act as a terminal
/// fixture instead of opening the application.
pub const FIXTURE_MODE_ARG: &str = "--first-screen-fixture";

pub struct Instance {
    pub number: u32,
    pub root: PathBuf,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
}

pub fn create(
    base: &Path,
    number: u32,
    theme: &str,
    width: u32,
    height: u32,
) -> Result<Instance, String> {
    let root = base.join(format!("{IDENTIFIER}.check-{number}"));
    create_private_dir(&root)?;
    let config_dir = root.join("config");
    fs::create_dir_all(&config_dir)
        .map_err(|error| format!("could not create {}: {error}", config_dir.display()))?;

    let database = Database::open_in_config_dir(&config_dir)?;
    let profiles: Vec<SavedProfile> =
        fixture_command("first-screen.profiles.json", "list_profiles")?;
    let groups: Vec<ProfileGroup> =
        fixture_command("first-screen.profiles.json", "list_profile_groups")?;
    let terminal_fixture: serde_json::Value = fixture_json("first-screen.terminal.json")?;
    let lines: Vec<String> = serde_json::from_value(terminal_fixture["lines"].clone())
        .map_err(|error| format!("first-screen terminal lines are invalid: {error}"))?;
    let background = if theme == "light" {
        "#ffffff"
    } else {
        "#1b1d23"
    };
    database.write(|transaction| {
        replace_groups(transaction, &groups)?;
        replace_profiles(transaction, &profiles)?;
        meta::set(transaction, "window_background", background)?;
        meta::set(
            transaction,
            "gpui_window_state",
            &json!({
                "bounds": { "x": 120.0, "y": 80.0, "width": width, "height": height },
                "maximized": false
            }),
        )?;
        Ok(())
    })?;

    write_config(&config_dir, theme)?;
    let output = write_terminal_fixture(&root, &lines)?;
    let program = std::env::current_exe()
        .map_err(|error| format!("could not locate the capture executable: {error}"))?;
    let arguments = fixture_arguments(&output);
    Ok(Instance {
        number,
        root,
        program,
        arguments,
    })
}

/// Reads a checked-in fixture from beside the crate's integration tests, so
/// the capture and its parsing tests agree on one location.
fn fixture_json<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let bytes =
        fs::read(&path).map_err(|error| format!("could not read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("could not parse {}: {error}", path.display()))
}

fn fixture_command<T: serde::de::DeserializeOwned>(name: &str, command: &str) -> Result<T, String> {
    let value: serde_json::Value = fixture_json(name)?;
    let answer = value["commands"][command].clone();
    if answer.is_null() {
        return Err(format!("{name} has no {command} fixture"));
    }
    serde_json::from_value(answer)
        .map_err(|error| format!("{name} {command} does not match its type: {error}"))
}

fn write_config(config_dir: &Path, theme: &str) -> Result<(), String> {
    let config = AppConfig {
        theme: if theme == "light" { "light" } else { "default" }.to_string(),
        theme_follow_system: false,
        theme_light: "light".to_string(),
        theme_dark: "default".to_string(),
        language: "en".to_string(),
        ui_scale_percent: 100,
        ..AppConfig::default()
    };
    let path = config_dir.join("config.json");
    let bytes = serde_json::to_vec_pretty(&config)
        .map_err(|error| format!("could not encode {}: {error}", path.display()))?;
    fs::write(&path, bytes).map_err(|error| format!("could not write {}: {error}", path.display()))
}

/// The fixture output path when this process was started as a fixture.
pub fn fixture_output_path() -> Option<PathBuf> {
    parse_fixture_output_path(std::env::args_os())
}

fn parse_fixture_output_path<I>(arguments: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = OsString>,
{
    let mut arguments = arguments.into_iter();
    let _program = arguments.next()?;
    if arguments.next()?.to_str() != Some(FIXTURE_MODE_ARG) {
        return None;
    }
    arguments.next().map(PathBuf::from)
}

/// Streams the fixed fixture bytes into the terminal and stays alive so the
/// tab keeps the same prompt state until the capture closes it.
pub fn run_fixture(output: &Path) -> Result<(), String> {
    let bytes = fs::read(output)
        .map_err(|error| format!("could not read {}: {error}", output.display()))?;
    {
        let stdout = io::stdout();
        let mut stdout = stdout.lock();
        stdout
            .write_all(&bytes)
            .map_err(|error| format!("could not write the fixture bytes: {error}"))?;
        stdout
            .flush()
            .map_err(|error| format!("could not flush the fixture bytes: {error}"))?;
    }
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn fixture_arguments(output: &Path) -> Vec<OsString> {
    vec![
        OsString::from(FIXTURE_MODE_ARG),
        output.as_os_str().to_os_string(),
    ]
}

fn terminal_bytes(lines: &[String]) -> Vec<u8> {
    lines.join("\r\n").into_bytes()
}

fn write_terminal_fixture(root: &Path, lines: &[String]) -> Result<PathBuf, String> {
    let output = root.join("terminal-output.bin");
    fs::write(&output, terminal_bytes(lines))
        .map_err(|error| format!("could not write {}: {error}", output.display()))?;
    Ok(output)
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
            .create(path)
            .map_err(|error| format!("could not create {}: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
            .map_err(|error| format!("could not create {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_capture_fixtures_parse() {
        let profiles: Vec<SavedProfile> =
            fixture_command("first-screen.profiles.json", "list_profiles")
                .expect("the profiles fixture parses");
        let groups: Vec<ProfileGroup> =
            fixture_command("first-screen.profiles.json", "list_profile_groups")
                .expect("the profile groups fixture parses");
        assert_eq!(profiles.len(), 4, "the capture waits for four profiles");
        assert!(!groups.is_empty());

        let terminal_fixture: serde_json::Value =
            fixture_json("first-screen.terminal.json").expect("the terminal fixture parses");
        let lines: Vec<String> = serde_json::from_value(terminal_fixture["lines"].clone())
            .expect("the terminal lines are a string array");
        assert!(!lines.is_empty());
    }

    #[test]
    fn fixture_bytes_join_lines_with_crlf_and_no_trailing_newline() {
        let lines = vec![
            "first".to_string(),
            "second".to_string(),
            "prompt$ ".to_string(),
        ];

        assert_eq!(
            terminal_bytes(&lines),
            b"first\r\nsecond\r\nprompt$ ".to_vec()
        );
        assert_eq!(terminal_bytes(&[]), Vec::<u8>::new());
        assert_eq!(terminal_bytes(&["only".to_string()]), b"only".to_vec());
    }

    #[test]
    fn fixture_arguments_round_trip_the_output_path() {
        let output = Path::new("terminal-output.bin");
        let arguments = fixture_arguments(output);
        assert_eq!(
            arguments,
            vec![
                OsString::from(FIXTURE_MODE_ARG),
                output.as_os_str().to_os_string(),
            ]
        );

        let command_line = std::iter::once(OsString::from("capture")).chain(arguments);
        assert_eq!(
            parse_fixture_output_path(command_line).as_deref(),
            Some(output)
        );
        assert_eq!(
            parse_fixture_output_path(vec![OsString::from("capture"), OsString::from("--theme"),]),
            None
        );
    }
}
