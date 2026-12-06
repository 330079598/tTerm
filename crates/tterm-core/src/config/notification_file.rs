//! Persists one Notification settings edit without replacing other settings
//! with a snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. A damaged file is never overwritten with defaults, and a sound or
//! bell choice the page cannot show is refused before anything is written.

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::{
    NOTIFICATION_SOUND_NAMES, NOTIFY_COMMAND_MIN_SECS_RANGE, TOAST_MAX_VISIBLE_RANGE,
};
use super::paths::ensure_config_dir;

/// The bell styles the setting may store.
const BELL_STYLES: [&str; 3] = ["visual", "sound", "none"];

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields the Notifications settings page edits, with `None` for a field
/// the edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotificationSettingsEdit {
    /// Whether anything is announced while the window is not in front.
    pub notifications_enabled: Option<bool>,
    /// Whether system notifications make a sound.
    pub notify_sound: Option<bool>,
    /// Which sound plays: a name from
    /// [`NOTIFICATION_SOUND_NAMES`], refused when it is not one.
    pub notify_sound_name: Option<String>,
    /// The name of the file the `"custom"` sound was copied from.
    pub notify_sound_file: Option<String>,
    /// How many in-app toasts stack at once, clamped to
    /// [`TOAST_MAX_VISIBLE_RANGE`].
    pub toast_max_visible: Option<u8>,
    /// Whether a finished command is announced.
    pub notify_command_finished: Option<bool>,
    /// The shortest command worth announcing, in seconds, clamped to
    /// [`NOTIFY_COMMAND_MIN_SECS_RANGE`].
    pub notify_command_min_secs: Option<u16>,
    /// Whether notifications programs ask for are announced.
    pub notify_terminal_requests: Option<bool>,
    /// Whether an AI agent waiting for the user is announced.
    pub notify_agent_waiting: Option<bool>,
    /// Whether an AI agent finishing its turn is announced.
    pub notify_agent_done: Option<bool>,
    /// AI agents' config directories chosen by hand, by agent key; each
    /// value is trimmed and a blank one is dropped.
    pub agent_config_dirs: Option<BTreeMap<String, String>>,
    /// What the terminal bell does: `"visual"`, `"sound"` or `"none"`, refused
    /// when it is not one of them.
    pub bell_style: Option<String>,
    /// Whether a bell in a terminal the user is not looking at is announced.
    pub bell_notify: Option<bool>,
}

/// The edit with every choice normalized, so the file and the in-memory config
/// cannot disagree about what a refused or out-of-range value means.
struct ResolvedEdit {
    notifications_enabled: Option<bool>,
    notify_sound: Option<bool>,
    notify_sound_name: Option<&'static str>,
    notify_sound_file: Option<String>,
    toast_max_visible: Option<u8>,
    notify_command_finished: Option<bool>,
    notify_command_min_secs: Option<u16>,
    notify_terminal_requests: Option<bool>,
    notify_agent_waiting: Option<bool>,
    notify_agent_done: Option<bool>,
    agent_config_dirs: Option<BTreeMap<String, String>>,
    bell_style: Option<&'static str>,
    bell_notify: Option<bool>,
}

impl NotificationSettingsEdit {
    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// Every choice is checked before any field is applied, so a refused value
    /// cannot leave a half-applied edit.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        self.resolve()?.apply_to_config(config);
        Ok(())
    }

    /// Checks every choice the edit makes, keeping the normalized values.
    fn resolve(&self) -> Result<ResolvedEdit, String> {
        Ok(ResolvedEdit {
            notifications_enabled: self.notifications_enabled,
            notify_sound: self.notify_sound,
            notify_sound_name: self
                .notify_sound_name
                .as_deref()
                .map(normalize_sound_name)
                .transpose()?,
            notify_sound_file: self.notify_sound_file.clone(),
            toast_max_visible: self.toast_max_visible.map(|count| {
                count.clamp(
                    *TOAST_MAX_VISIBLE_RANGE.start(),
                    *TOAST_MAX_VISIBLE_RANGE.end(),
                )
            }),
            notify_command_finished: self.notify_command_finished,
            notify_command_min_secs: self.notify_command_min_secs.map(|secs| {
                secs.clamp(
                    *NOTIFY_COMMAND_MIN_SECS_RANGE.start(),
                    *NOTIFY_COMMAND_MIN_SECS_RANGE.end(),
                )
            }),
            notify_terminal_requests: self.notify_terminal_requests,
            notify_agent_waiting: self.notify_agent_waiting,
            notify_agent_done: self.notify_agent_done,
            agent_config_dirs: self
                .agent_config_dirs
                .as_ref()
                .map(normalize_agent_config_dirs),
            bell_style: self
                .bell_style
                .as_deref()
                .map(normalize_bell_style)
                .transpose()?,
            bell_notify: self.bell_notify,
        })
    }
}

impl ResolvedEdit {
    /// Writes every normalized choice into the in-memory config.
    fn apply_to_config(&self, config: &mut AppConfig) {
        if let Some(enabled) = self.notifications_enabled {
            config.notifications_enabled = enabled;
        }
        if let Some(sound) = self.notify_sound {
            config.notify_sound = sound;
        }
        if let Some(name) = self.notify_sound_name {
            config.notify_sound_name = name.to_owned();
        }
        if let Some(file) = &self.notify_sound_file {
            config.notify_sound_file = file.clone();
        }
        if let Some(count) = self.toast_max_visible {
            config.toast_max_visible = count;
        }
        if let Some(finished) = self.notify_command_finished {
            config.notify_command_finished = finished;
        }
        if let Some(secs) = self.notify_command_min_secs {
            config.notify_command_min_secs = secs;
        }
        if let Some(requests) = self.notify_terminal_requests {
            config.notify_terminal_requests = requests;
        }
        if let Some(waiting) = self.notify_agent_waiting {
            config.notify_agent_waiting = waiting;
        }
        if let Some(done) = self.notify_agent_done {
            config.notify_agent_done = done;
        }
        if let Some(dirs) = &self.agent_config_dirs {
            config.agent_config_dirs = dirs.clone();
        }
        if let Some(style) = self.bell_style {
            config.bell_style = style.to_owned();
        }
        if let Some(notify) = self.bell_notify {
            config.bell_notify = notify;
        }
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        if let Some(enabled) = self.notifications_enabled {
            insert(fields, "notifications_enabled", &enabled)?;
        }
        if let Some(sound) = self.notify_sound {
            insert(fields, "notify_sound", &sound)?;
        }
        if let Some(name) = self.notify_sound_name {
            insert(fields, "notify_sound_name", name)?;
        }
        if let Some(file) = &self.notify_sound_file {
            insert(fields, "notify_sound_file", file)?;
        }
        if let Some(count) = self.toast_max_visible {
            insert(fields, "toast_max_visible", &count)?;
        }
        if let Some(finished) = self.notify_command_finished {
            insert(fields, "notify_command_finished", &finished)?;
        }
        if let Some(secs) = self.notify_command_min_secs {
            insert(fields, "notify_command_min_secs", &secs)?;
        }
        if let Some(requests) = self.notify_terminal_requests {
            insert(fields, "notify_terminal_requests", &requests)?;
        }
        if let Some(waiting) = self.notify_agent_waiting {
            insert(fields, "notify_agent_waiting", &waiting)?;
        }
        if let Some(done) = self.notify_agent_done {
            insert(fields, "notify_agent_done", &done)?;
        }
        if let Some(dirs) = &self.agent_config_dirs {
            insert(fields, "agent_config_dirs", dirs)?;
        }
        if let Some(style) = self.bell_style {
            insert(fields, "bell_style", style)?;
        }
        if let Some(notify) = self.bell_notify {
            insert(fields, "bell_notify", &notify)?;
        }
        Ok(())
    }
}

/// Updates the Notification settings in the shared file format, or creates a
/// complete first config, and returns the saved settings.
pub fn save_notification_settings(edit: &NotificationSettingsEdit) -> Result<AppConfig, String> {
    update_notification_settings(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Notification settings at `path` without touching any field the
/// edit leaves unset.
pub fn update_notification_settings(
    path: &Path,
    edit: &NotificationSettingsEdit,
) -> Result<AppConfig, String> {
    let _edit = super::edit::lock()?;
    // A refused value must change neither the file nor the returned config, so
    // every choice is checked before the file is read.
    let resolved = edit.resolve()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            resolved.apply_to_config(&mut config);
            super::compatible_file::save_at(path, &config)?;
            return normalized_at(path);
        }
        Err(error) => {
            return Err(format!(
                "Cannot read settings at '{}': {error}",
                path.display()
            ));
        }
    };
    serde_json::from_str::<AppConfig>(&previous).map_err(|error| {
        format!(
            "Repair the settings at '{}' before saving: {error}",
            path.display()
        )
    })?;
    let mut fields: Fields = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    resolved.write_fields(&mut fields)?;
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)?;
    normalized_at(path)
}

/// The settings as both clients read them after a save.
fn normalized_at(path: &Path) -> Result<AppConfig, String> {
    let loaded = super::load_config_at(path)?;
    super::app_config_normalize::normalize_loaded_config(&loaded).map_err(|error| {
        format!(
            "Cannot normalize the settings at '{}': {error}",
            path.display()
        )
    })
}

/// Stores `value` as the JSON for `field`, leaving every other field as it was.
fn insert<T>(fields: &mut Fields, field: &str, value: &T) -> Result<(), String>
where
    T: Serialize + ?Sized,
{
    let raw = to_raw_value(value).map_err(|error| error.to_string())?;
    fields.insert(field.to_owned(), raw);
    Ok(())
}

/// The sound the page's choice means, or an error naming the choices when it
/// is not one of them.
fn normalize_sound_name(value: &str) -> Result<&'static str, String> {
    NOTIFICATION_SOUND_NAMES
        .into_iter()
        .find(|name| *name == value)
        .ok_or_else(|| {
            format!(
                "The notification sound '{value}' is not one of {}.",
                NOTIFICATION_SOUND_NAMES.join(", ")
            )
        })
}

/// The bell style the page's choice means, or an error naming the choices when
/// it is not one of them.
fn normalize_bell_style(value: &str) -> Result<&'static str, String> {
    BELL_STYLES
        .into_iter()
        .find(|style| *style == value)
        .ok_or_else(|| format!("The bell style '{value}' is not 'visual', 'sound' or 'none'."))
}

/// The config directories an edit stores: each value trimmed, and the entry
/// dropped when nothing is left, so clearing the field resets the agent.
fn normalize_agent_config_dirs(dirs: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    dirs.iter()
        .filter_map(|(agent, dir)| {
            let dir = dir.trim();
            (!dir.is_empty()).then(|| (agent.clone(), dir.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
    }

    fn seeded(config: &AppConfig) -> (PathBuf, String) {
        let path = temp_path();
        let content = serde_json::to_string_pretty(config).expect("config serializes");
        fs::write(&path, &content).expect("seed config");
        (path, content)
    }

    fn stored_dirs(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(agent, dir)| ((*agent).to_owned(), (*dir).to_owned()))
            .collect()
    }

    fn every_field() -> NotificationSettingsEdit {
        NotificationSettingsEdit {
            notifications_enabled: Some(false),
            notify_sound: Some(false),
            notify_sound_name: Some("chime".to_string()),
            notify_sound_file: Some("bell.wav".to_string()),
            toast_max_visible: Some(2),
            notify_command_finished: Some(false),
            notify_command_min_secs: Some(45),
            notify_terminal_requests: Some(false),
            notify_agent_waiting: Some(false),
            notify_agent_done: Some(false),
            agent_config_dirs: Some(stored_dirs(&[("codex", "D:\\codex"), ("pi", "  ")])),
            bell_style: Some("sound".to_string()),
            bell_notify: Some(true),
        }
    }

    #[test]
    fn saving_every_notification_field_keeps_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 23,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = update_notification_settings(&path, &every_field()).expect("notification save");

        let on_disk = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&on_disk).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.font_size, 23);
        assert!(!reloaded.notifications_enabled);
        assert!(!reloaded.notify_sound);
        assert_eq!(reloaded.notify_sound_name, "chime");
        assert_eq!(reloaded.notify_sound_file, "bell.wav");
        assert_eq!(reloaded.toast_max_visible, 2);
        assert!(!reloaded.notify_command_finished);
        assert_eq!(reloaded.notify_command_min_secs, 45);
        assert!(!reloaded.notify_terminal_requests);
        assert!(!reloaded.notify_agent_waiting);
        assert!(!reloaded.notify_agent_done);
        assert_eq!(
            reloaded.agent_config_dirs,
            stored_dirs(&[("codex", "D:\\codex")])
        );
        assert_eq!(reloaded.bell_style, "sound");
        assert!(reloaded.bell_notify);
        assert_eq!(saved.bell_style, "sound");
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        let saved = update_notification_settings(&path, &every_field()).expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        assert_eq!(reloaded.notify_sound_name, "chime");
        assert_eq!(reloaded.bell_style, "sound");
        assert_eq!(saved.toast_max_visible, 2);
        assert_eq!(
            reloaded.agent_config_dirs,
            stored_dirs(&[("codex", "D:\\codex")])
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_numeric_ranges_are_clamped() {
        for (asked, expected) in [
            (0_u8, *TOAST_MAX_VISIBLE_RANGE.start()),
            (1, 1),
            (
                *TOAST_MAX_VISIBLE_RANGE.end(),
                *TOAST_MAX_VISIBLE_RANGE.end(),
            ),
            (
                *TOAST_MAX_VISIBLE_RANGE.end() + 1,
                *TOAST_MAX_VISIBLE_RANGE.end(),
            ),
            (u8::MAX, *TOAST_MAX_VISIBLE_RANGE.end()),
        ] {
            let (path, _) = seeded(&AppConfig::default());
            update_notification_settings(
                &path,
                &NotificationSettingsEdit {
                    toast_max_visible: Some(asked),
                    ..NotificationSettingsEdit::default()
                },
            )
            .expect("clamped edit");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.toast_max_visible, expected, "asked {asked}");
            fs::remove_file(path).expect("remove config");
        }

        for (asked, expected) in [
            (0_u16, *NOTIFY_COMMAND_MIN_SECS_RANGE.start()),
            (1, 1),
            (
                *NOTIFY_COMMAND_MIN_SECS_RANGE.end(),
                *NOTIFY_COMMAND_MIN_SECS_RANGE.end(),
            ),
            (
                *NOTIFY_COMMAND_MIN_SECS_RANGE.end() + 1,
                *NOTIFY_COMMAND_MIN_SECS_RANGE.end(),
            ),
            (u16::MAX, *NOTIFY_COMMAND_MIN_SECS_RANGE.end()),
        ] {
            let (path, _) = seeded(&AppConfig::default());
            update_notification_settings(
                &path,
                &NotificationSettingsEdit {
                    notify_command_min_secs: Some(asked),
                    ..NotificationSettingsEdit::default()
                },
            )
            .expect("clamped edit");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.notify_command_min_secs, expected, "asked {asked}");
            fs::remove_file(path).expect("remove config");
        }
    }

    #[test]
    fn every_offered_sound_name_is_stored_and_any_other_is_refused() {
        for name in NOTIFICATION_SOUND_NAMES {
            let (path, _) = seeded(&AppConfig::default());
            update_notification_settings(
                &path,
                &NotificationSettingsEdit {
                    notify_sound_name: Some(name.to_string()),
                    ..NotificationSettingsEdit::default()
                },
            )
            .expect("offered sound saves");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.notify_sound_name, name);
            fs::remove_file(path).expect("remove config");
        }

        let (path, content) = seeded(&AppConfig::default());
        let error = update_notification_settings(
            &path,
            &NotificationSettingsEdit {
                notify_sound_name: Some("trumpet".to_string()),
                ..NotificationSettingsEdit::default()
            },
        )
        .expect_err("an unknown sound is refused");

        assert!(error.contains("trumpet"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_bell_style_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = update_notification_settings(
            &path,
            &NotificationSettingsEdit {
                bell_style: Some("flash".to_string()),
                ..NotificationSettingsEdit::default()
            },
        )
        .expect_err("an unknown bell style is refused");

        assert!(error.contains("flash"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_agent_config_dirs_are_trimmed_and_blanks_dropped() {
        let (path, _) = seeded(&AppConfig::default());

        update_notification_settings(
            &path,
            &NotificationSettingsEdit {
                agent_config_dirs: Some(stored_dirs(&[
                    ("claudeCode", "  /home/me/.claude  "),
                    ("codex", ""),
                    ("openCode", "   "),
                    ("pi", "/home/me/.pi/agent"),
                ])),
                ..NotificationSettingsEdit::default()
            },
        )
        .expect("directories save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(
            reloaded.agent_config_dirs,
            stored_dirs(&[
                ("claudeCode", "/home/me/.claude"),
                ("pi", "/home/me/.pi/agent")
            ])
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("damaged config");
            let edit = NotificationSettingsEdit {
                notifications_enabled: Some(true),
                ..NotificationSettingsEdit::default()
            };
            assert!(update_notification_settings(&path, &edit).is_err());
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_edit_that_sets_no_field_leaves_the_config_alone() {
        let mut config = AppConfig {
            font_size: 19,
            ..AppConfig::default()
        };
        let before = serde_json::to_value(&config).expect("serialize config");

        NotificationSettingsEdit::default()
            .apply_to_config(&mut config)
            .expect("empty edit");

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }

    #[test]
    fn a_refused_choice_applies_no_other_field() {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(
            NotificationSettingsEdit {
                notifications_enabled: Some(false),
                bell_style: Some("flash".to_string()),
                ..NotificationSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .is_err()
        );

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }
}
