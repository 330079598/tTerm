//! What a terminal wants attention for, and how the window announces it.
//!
//! This mirrors `src/hooks/useTerminalNotifications.tsx`: every tab follows its
//! command timer, its agent tracker and the notifications programs send, and
//! each event goes through [`decide_attention`]. A tab out of sight is marked,
//! and the event is announced in the app while the window is in front or by
//! the system while it is not.
//!
//! The decision logic, the rate limits, the bell and the unseen count live
//! here without a window, so [`NotificationHooks`] can record them in a test
//! and the window can apply them to real toasts, notifications and the app
//! icon. The window wiring is in [`window`].

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::Subscription;
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::status::{
    AGENT_WAIT_ANNOUNCE_DELAY_MS, AgentAnnouncement, AgentAnnouncementState,
    AgentStatus as CoreAgentStatus, AgentTracker, AgentTrackerCallbacks, AgentTrackerRegistry,
};
use tterm_core::attention_reports::AttentionReports;
use tterm_core::config::AppConfig;
use tterm_core::notification::terminal::{
    CommandTimer, NotificationSettings, TabAttentionLevel as NotificationLevel,
    TerminalAttentionEvent, decide_attention,
};
use tterm_core::workspace::tab_attention::{
    AgentActivity as StoreAgentActivity, AgentStatus as StoreAgentStatus, TabAttentionLevel,
    TabAttentionStore,
};
use tterm_terminal::session_reports::SessionReport;
use tterm_ui::components::toast::ToastVariant;

mod hint;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod text;
mod window;

pub(super) use window::{attach_tab_notifications, bell_flash_overlay};

/// Announcements of one tab closer together than this are dropped.
pub(super) const MIN_INTERVAL_MS: u64 = 2000;
/// A program ringing over and over announces it once in this long.
pub(super) const BELL_MIN_INTERVAL_MS: u64 = 30_000;
/// Bells closer together than this ring once, as `bellSound.ts` decides.
pub(super) const BELL_SOUND_DEBOUNCE_MS: u64 = 150;
/// How long the visual bell flashes a pane.
pub(super) const BELL_FLASH_MS: u64 = 150;
/// The OSC code an agent report travels under.
const AGENT_OSC_CODE: i64 = 777;

/// The current Unix time in milliseconds, as the timers count it.
pub(crate) fn now_ms() -> u64 {
    u64::try_from(tterm_core::ssh::store::now_unix_ms()).unwrap_or(0)
}

/// What the settings say the bell does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BellStyle {
    Visual,
    Sound,
    None,
}

impl BellStyle {
    fn from_config(value: &str) -> Self {
        match value {
            "visual" => Self::Visual,
            "sound" => Self::Sound,
            _ => Self::None,
        }
    }
}

/// The sound a system notification makes, decided before it is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct NotificationSound {
    /// Whether the notification makes a sound at all.
    pub enabled: bool,
    /// `system`, `custom` or one of the built-in tone names.
    pub name: String,
    /// The copied sound file's name, when the settings picked one.
    pub file: String,
}

impl NotificationSound {
    /// The plan the controller hands the system notification.
    ///
    /// The system's own sound is used when it is picked or when no file was
    /// picked for `custom`; a tone or file is played by tTerm itself.
    fn plan(&self) -> NotificationSoundPlan {
        if !self.enabled {
            return NotificationSoundPlan::None;
        }
        match self.name.as_str() {
            "system" => NotificationSoundPlan::System,
            "custom" if self.file.trim().is_empty() => NotificationSoundPlan::System,
            "custom" => NotificationSoundPlan::Custom,
            name => NotificationSoundPlan::Builtin(name.to_string()),
        }
    }
}

/// How a system notification's sound is produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NotificationSoundPlan {
    /// Silent.
    None,
    /// The OS plays the sound it uses for the app.
    System,
    /// tTerm plays this built-in tone.
    Builtin(String),
    /// tTerm plays the copied sound file.
    Custom,
}

/// The live notification preferences, read from the configuration.
#[derive(Clone, Debug)]
pub(super) struct NotificationPreferences {
    pub settings: NotificationSettings,
    pub bell_style: BellStyle,
    pub sound: NotificationSound,
    pub toast_max_visible: usize,
    pub custom_agents: BTreeMap<String, CustomAgent>,
}

impl NotificationPreferences {
    /// Reads every preference the announcements follow.
    pub(super) fn from_config(config: &AppConfig) -> Self {
        Self {
            settings: NotificationSettings {
                notifications_enabled: config.notifications_enabled,
                notify_command_finished: config.notify_command_finished,
                notify_command_min_secs: f64::from(config.notify_command_min_secs),
                notify_terminal_requests: config.notify_terminal_requests,
                notify_agent_waiting: config.notify_agent_waiting,
                notify_agent_done: config.notify_agent_done,
                bell_notify: config.bell_notify,
            },
            bell_style: BellStyle::from_config(&config.bell_style),
            sound: NotificationSound {
                enabled: config.notify_sound,
                name: config.notify_sound_name.clone(),
                file: config.notify_sound_file.clone(),
            },
            toast_max_visible: usize::from(config.toast_max_visible),
            custom_agents: config.custom_agents.clone(),
        }
    }
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self::from_config(&AppConfig::default())
    }
}

/// What one announcement says, before the window localizes it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum NotificationBody {
    /// A program asked for a notification.
    Request { title: Option<String>, body: String },
    /// The terminal bell rang.
    Bell,
    /// An agent announced a state.
    Agent {
        agent: String,
        state: AgentAnnouncementState,
    },
    /// A command finished.
    Command {
        command: Option<String>,
        exit_code: Option<i64>,
        duration_ms: f64,
    },
}

impl NotificationBody {
    fn of(event: &TerminalAttentionEvent) -> Self {
        match event {
            TerminalAttentionEvent::Command {
                command,
                exit_code,
                duration_ms,
            } => Self::Command {
                command: command.clone(),
                exit_code: *exit_code,
                duration_ms: *duration_ms,
            },
            TerminalAttentionEvent::Request { title, body } => Self::Request {
                title: title.clone(),
                body: body.clone(),
            },
            TerminalAttentionEvent::Agent(announcement) => Self::Agent {
                agent: announcement.agent.clone(),
                state: announcement.state,
            },
            TerminalAttentionEvent::Bell => Self::Bell,
        }
    }
}

/// One announcement the controller decided to show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Announcement {
    /// The tab that raised it.
    pub tab_id: String,
    /// What happened.
    pub body: NotificationBody,
    /// The sound the system notification makes.
    pub sound: NotificationSoundPlan,
}

/// The side effects a window applies for the controller.
///
/// Tests record them, so the decisions and the rate limits need no window.
pub(super) trait NotificationHooks {
    /// Shows one system notification.
    fn show_system(&mut self, announcement: Announcement);
    /// Shows an in-app toast for the announcement's tab, replacing that
    /// tab's earlier toast.
    fn show_toast(&mut self, announcement: Announcement, variant: ToastVariant);
    /// Takes down the toast a tab raised.
    fn dismiss_toast(&mut self, tab_id: &str);
    /// Mirrors the unseen total on the app icon, the taskbar and the tray.
    fn set_badge(&mut self, count: u32);
    /// Flashes the pane a bell rang in.
    fn flash_bell(&mut self, tab_id: String);
    /// Plays the terminal bell.
    fn play_bell(&mut self);
    /// Wakes the tab once its agent has waited long enough to announce.
    fn schedule_poll(&mut self, tab_id: String, at_ms: u64);
    /// Repaints what the controller changed.
    fn request_repaint(&mut self);
}

/// What an agent tracker callback reports back to its tab.
enum AgentSignal {
    Status(Option<CoreAgentStatus>),
    Agent(Option<String>),
    Announce(AgentAnnouncement),
}

/// Which rate limit an announcement falls under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AnnouncementKind {
    Event,
    Bell,
}

impl AnnouncementKind {
    fn of(event: &TerminalAttentionEvent) -> Self {
        match event {
            TerminalAttentionEvent::Bell => Self::Bell,
            _ => Self::Event,
        }
    }

    fn min_interval_ms(self) -> u64 {
        match self {
            Self::Event => MIN_INTERVAL_MS,
            Self::Bell => BELL_MIN_INTERVAL_MS,
        }
    }
}

type PendingEvents = Rc<RefCell<Vec<TerminalAttentionEvent>>>;
type PendingSignals = Rc<RefCell<Vec<AgentSignal>>>;

/// One tab's command timer, agent tracker and bell flash.
struct TabNotifications {
    timer: CommandTimer,
    reports: AttentionReports,
    tracker: AgentTracker,
    /// The line typed at the prompt, which names the command when the shell
    /// reports no command line of its own.
    typed: String,
    /// Where the attention reports put their events for the controller.
    pending: PendingEvents,
    /// Where the agent tracker puts its callbacks for the controller.
    signals: PendingSignals,
    /// When the visual bell flash ends.
    flash_until_ms: Option<u64>,
}

impl TabNotifications {
    fn new(registry: Arc<AgentTrackerRegistry>) -> Self {
        let pending: PendingEvents = Rc::new(RefCell::new(Vec::new()));
        let signals: PendingSignals = Rc::new(RefCell::new(Vec::new()));
        let reports = {
            let pending = Rc::clone(&pending);
            AttentionReports::new(move |event| pending.borrow_mut().push(event), |_| {})
        };
        let tracker = {
            let signals = Rc::clone(&signals);
            AgentTracker::with_registry(
                registry,
                AgentTrackerCallbacks {
                    initial_session: None,
                    shell_cwd: None,
                    on_status: Box::new({
                        let signals = Rc::clone(&signals);
                        move |status| {
                            signals.borrow_mut().push(AgentSignal::Status(status));
                        }
                    }),
                    on_agent: Box::new({
                        let signals = Rc::clone(&signals);
                        move |agent| {
                            signals.borrow_mut().push(AgentSignal::Agent(agent));
                        }
                    }),
                    on_announce: Box::new({
                        let signals = Rc::clone(&signals);
                        move |announcement| {
                            signals
                                .borrow_mut()
                                .push(AgentSignal::Announce(announcement));
                        }
                    }),
                },
                AGENT_WAIT_ANNOUNCE_DELAY_MS,
            )
        };
        Self {
            timer: CommandTimer::new(),
            reports,
            tracker,
            typed: String::new(),
            pending,
            signals,
            flash_until_ms: None,
        }
    }

    /// Takes the events the attention reports collected while handling a
    /// payload, so the controller can decide on them in order.
    fn take_events(&self) -> Vec<TerminalAttentionEvent> {
        self.pending.borrow_mut().drain(..).collect()
    }

    fn take_signals(&self) -> Vec<AgentSignal> {
        self.signals.borrow_mut().drain(..).collect()
    }
}

/// Every tab's notification state and the decisions the window applies.
pub(super) struct NotificationController {
    attention: Rc<RefCell<TabAttentionStore>>,
    /// The session ownership shared by this window's notification trackers.
    agent_registry: Arc<AgentTrackerRegistry>,
    preferences: NotificationPreferences,
    tabs: HashMap<String, TabNotifications>,
    /// The last time each tab announced a kind of event.
    last_announced: HashMap<(String, AnnouncementKind), u64>,
    /// The last time the bell sounded, for its own debounce.
    last_bell_sound_ms: Option<u64>,
    /// Whether the window is in front, as the announcement decision reads it.
    window_focused: bool,
    /// The unseen total the app icon already shows.
    badge: u32,
    /// Keeps the activation observer alive for the window's lifetime.
    activation: Option<Subscription>,
}

impl NotificationController {
    /// Creates a controller over the workspace's attention store.
    pub(super) fn new(attention: Rc<RefCell<TabAttentionStore>>) -> Self {
        Self {
            attention,
            agent_registry: Arc::new(AgentTrackerRegistry::new()),
            preferences: NotificationPreferences::default(),
            tabs: HashMap::new(),
            last_announced: HashMap::new(),
            last_bell_sound_ms: None,
            window_focused: false,
            badge: 0,
            activation: None,
        }
    }

    /// The attention store every binding shares.
    fn store(&self) -> std::cell::RefMut<'_, TabAttentionStore> {
        self.attention.borrow_mut()
    }

    fn tab_mut(&mut self, tab_id: &str) -> &mut TabNotifications {
        let registry = Arc::clone(&self.agent_registry);
        let custom_agents = &self.preferences.custom_agents;
        self.tabs.entry(tab_id.to_owned()).or_insert_with(|| {
            let mut tab = TabNotifications::new(registry);
            tab.tracker.set_custom_agents(custom_agents);
            tab
        })
    }

    /// Adopts the saved preferences; the toast limit is applied by the
    /// window's own stack.
    pub(super) fn set_preferences(&mut self, preferences: NotificationPreferences) {
        self.preferences = preferences;
        for tab in self.tabs.values_mut() {
            tab.tracker
                .set_custom_agents(&self.preferences.custom_agents);
        }
    }

    /// Whether the window's activation observer is installed.
    pub(super) fn has_activation(&self) -> bool {
        self.activation.is_some()
    }

    /// Keeps the window's activation observer alive for its lifetime.
    pub(super) fn set_activation(&mut self, subscription: Subscription) {
        self.activation = Some(subscription);
    }

    /// Records whether the window is in front. Coming back to it answers what
    /// the panes in sight wanted attention for.
    pub(super) fn set_window_focused(
        &mut self,
        focused: bool,
        visible_tabs: &[String],
        hooks: &mut dyn NotificationHooks,
    ) {
        self.window_focused = focused;
        if !focused {
            return;
        }
        for tab_id in visible_tabs {
            self.clear_tab(tab_id, hooks);
        }
    }

    /// Answers a tab's mark and unseen count because the user looks at it,
    /// and takes its toast down.
    pub(super) fn clear_tab(&mut self, tab_id: &str, hooks: &mut dyn NotificationHooks) {
        let cleared = self.store().clear_tab_attention(tab_id);
        hooks.dismiss_toast(tab_id);
        if cleared {
            hooks.request_repaint();
        }
        self.sync_badge(hooks);
    }

    /// Drops a closed tab's timer, tracker and bell state, releasing any
    /// agent session it still owned.
    pub(super) fn remove_tab(&mut self, tab_id: &str) {
        self.tabs.remove(tab_id);
        self.last_announced.retain(|(id, _), _| id != tab_id);
    }

    /// Whether the visual bell flash is still running for a tab.
    pub(super) fn bell_flash_active(&self, tab_id: &str, now_ms: u64) -> bool {
        self.tabs
            .get(tab_id)
            .and_then(|tab| tab.flash_until_ms)
            .is_some_and(|until| until > now_ms)
    }

    /// Ends one tab's visual bell flash.
    pub(super) fn clear_bell_flash(&mut self, tab_id: &str) {
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.flash_until_ms = None;
        }
    }

    /// Handles one report from `tab_id`'s session.
    pub(super) fn session_report(
        &mut self,
        tab_id: &str,
        report: SessionReport,
        now_ms: u64,
        tab_visible: bool,
        tab_focused: bool,
        hooks: &mut dyn NotificationHooks,
    ) {
        // The hint is settled before the tracker reads the reports that do
        // it outright: a prompt or a finished command clears it, a reported
        // command line confirms its agent, and a command start makes a typed
        // hint durable. An agent report settles it only once the tracker
        // accepts that report, below.
        let hint_change = hint::hint_for_report(&report, &self.preferences.custom_agents);
        if let Some(change) = hint_change {
            self.apply_agent_hint(tab_id, change, now_ms, hooks);
        }
        let (mut events, signals, accepted_agent_report) = {
            let tab = self.tab_mut(tab_id);
            let mut events = Vec::new();
            let accepted_agent_report = match report {
                SessionReport::OscNotification { code, data } => {
                    tab.reports
                        .handle_osc(&mut tab.tracker, i64::from(code), &data, now_ms)
                }
                // An agent report is the payload of an OSC 777, so the same
                // handler parses and applies it.
                SessionReport::AgentReport(data) => {
                    tab.reports
                        .handle_osc(&mut tab.tracker, AGENT_OSC_CODE, &data, now_ms)
                }
                SessionReport::Prompt => {
                    tab.timer.prompt();
                    tab.tracker.reset();
                    false
                }
                SessionReport::CommandStarted => {
                    tab.timer.start(now_ms as i64);
                    false
                }
                SessionReport::CommandDone { exit_code } => {
                    if let Some(finished) = tab.timer.finish(exit_code, now_ms as i64) {
                        events.push(TerminalAttentionEvent::Command {
                            command: finished.command,
                            exit_code: finished.exit_code,
                            duration_ms: finished.duration_ms as f64,
                        });
                    }
                    false
                }
                SessionReport::CommandLine(line) => {
                    tab.timer.set_command(&line);
                    false
                }
                // WSL tab metadata is not an announcement; the window applies
                // an OS report to the tab's distribution before this runs.
                SessionReport::OsReport(_) | SessionReport::Cwd(_) => false,
            };
            events.extend(tab.take_events());
            (events, tab.take_signals(), accepted_agent_report)
        };
        // Only the report this pane's tracker accepted ends the hint; a
        // report another pane owns leaves the hint standing.
        if accepted_agent_report {
            self.apply_agent_hint(tab_id, hint::AgentHintChange::Clear, now_ms, hooks);
        }
        events.extend(self.apply_agent_signals(tab_id, signals, now_ms, hooks));
        for event in events {
            self.record(tab_id, event, now_ms, tab_visible, tab_focused, hooks);
        }
    }

    /// Handles one bell, applying the style and then the notification rules.
    ///
    /// The mark the bell leaves is the window's own concern: a tab out of
    /// sight is marked before any style is considered.
    pub(super) fn bell(
        &mut self,
        tab_id: &str,
        now_ms: u64,
        tab_visible: bool,
        tab_focused: bool,
        hooks: &mut dyn NotificationHooks,
    ) {
        match self.preferences.bell_style {
            BellStyle::Visual => {
                if tab_visible {
                    self.tab_mut(tab_id).flash_until_ms = Some(now_ms + BELL_FLASH_MS);
                    hooks.flash_bell(tab_id.to_owned());
                }
            }
            BellStyle::Sound => {
                let due = self
                    .last_bell_sound_ms
                    .is_none_or(|last| now_ms.saturating_sub(last) >= BELL_SOUND_DEBOUNCE_MS);
                if due {
                    self.last_bell_sound_ms = Some(now_ms);
                    hooks.play_bell();
                }
            }
            BellStyle::None => {}
        }
        if self.preferences.bell_style != BellStyle::None {
            self.record(
                tab_id,
                TerminalAttentionEvent::Bell,
                now_ms,
                tab_visible,
                tab_focused,
                hooks,
            );
        }
    }

    /// Fires an agent's waiting announcement once its deadline passed, and
    /// drops a guessed hint whose deadline also passed.
    pub(super) fn poll(
        &mut self,
        tab_id: &str,
        now_ms: u64,
        tab_visible: bool,
        tab_focused: bool,
        hooks: &mut dyn NotificationHooks,
    ) {
        self.expire_agent_hint(tab_id, now_ms, hooks);
        let (mut events, signals) = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            tab.tracker.poll(now_ms);
            (tab.take_events(), tab.take_signals())
        };
        events.extend(self.apply_agent_signals(tab_id, signals, now_ms, hooks));
        for event in events {
            self.record(tab_id, event, now_ms, tab_visible, tab_focused, hooks);
        }
    }

    /// Applies the decision for one event, with the rate limits the React
    /// hook uses.
    fn record(
        &mut self,
        tab_id: &str,
        event: TerminalAttentionEvent,
        now_ms: u64,
        tab_visible: bool,
        tab_focused: bool,
        hooks: &mut dyn NotificationHooks,
    ) {
        let decision = decide_attention(
            &event,
            &self.preferences.settings,
            self.window_focused,
            tab_visible,
            tab_focused,
        );
        if let Some(level) = decision.mark {
            self.mark(tab_id, level, hooks);
        }
        if !decision.system && !decision.toast {
            return;
        }
        let kind = AnnouncementKind::of(&event);
        if !self.allow_announcement(tab_id, kind, now_ms) {
            return;
        }
        let announcement = Announcement {
            tab_id: tab_id.to_owned(),
            body: NotificationBody::of(&event),
            sound: self.preferences.sound.plan(),
        };
        if decision.system {
            hooks.show_system(announcement);
        } else {
            hooks.show_toast(announcement, variant_of(&event));
        }
        self.count(tab_id);
        self.sync_badge(hooks);
    }

    /// Raises a tab's mark, repainting only when it changed.
    fn mark(&mut self, tab_id: &str, level: NotificationLevel, hooks: &mut dyn NotificationHooks) {
        if self.store().mark_tab_attention(tab_id, store_level(level)) {
            hooks.request_repaint();
        }
    }

    /// Counts one unseen notification and asks for the badge update.
    fn count(&mut self, tab_id: &str) {
        self.store().count_tab_notification(tab_id);
    }

    /// Records whether an announcement may happen now, under the per-tab and
    /// per-kind rate limits.
    fn allow_announcement(&mut self, tab_id: &str, kind: AnnouncementKind, now_ms: u64) -> bool {
        let key = (tab_id.to_owned(), kind);
        let last = self.last_announced.get(&key).copied();
        if last.is_some_and(|last| now_ms.saturating_sub(last) < kind.min_interval_ms()) {
            return false;
        }
        self.last_announced.insert(key, now_ms);
        true
    }

    /// Mirrors the unseen total on the app icon when it changed.
    fn sync_badge(&mut self, hooks: &mut dyn NotificationHooks) {
        let total = self.store().unseen_notification_total();
        let total = u32::try_from(total).unwrap_or(u32::MAX);
        if total == self.badge {
            return;
        }
        self.badge = total;
        hooks.set_badge(total);
    }

    /// Applies one agent callback, updating the tab strip and collecting the
    /// announcements the tracker produced.
    fn apply_agent_signals(
        &mut self,
        tab_id: &str,
        signals: Vec<AgentSignal>,
        now_ms: u64,
        hooks: &mut dyn NotificationHooks,
    ) -> Vec<TerminalAttentionEvent> {
        let mut events = Vec::new();
        for signal in signals {
            match signal {
                AgentSignal::Status(status) => {
                    let waiting = status.as_ref().is_some_and(|status| {
                        status.activity == tterm_core::agents::status::AgentActivity::Waiting
                    });
                    if self
                        .store()
                        .set_tab_agent_status(tab_id, status.as_ref().map(store_agent_status))
                    {
                        hooks.request_repaint();
                    }
                    if waiting {
                        hooks.schedule_poll(
                            tab_id.to_owned(),
                            now_ms.saturating_add(AGENT_WAIT_ANNOUNCE_DELAY_MS),
                        );
                    }
                }
                AgentSignal::Agent(agent) => {
                    if self.store().set_tab_running_agent(tab_id, agent.as_deref()) {
                        hooks.request_repaint();
                    }
                }
                AgentSignal::Announce(announcement) => {
                    events.push(TerminalAttentionEvent::Agent(announcement));
                }
            }
        }
        events
    }
}

/// The toast variant an event raises: a failure is worth a red card.
fn variant_of(event: &TerminalAttentionEvent) -> ToastVariant {
    match event {
        TerminalAttentionEvent::Command {
            exit_code: Some(code),
            ..
        } if *code != 0 => ToastVariant::Destructive,
        TerminalAttentionEvent::Agent(announcement)
            if announcement.state == AgentAnnouncementState::Error =>
        {
            ToastVariant::Destructive
        }
        _ => ToastVariant::Default,
    }
}

/// The store's own level for the notification decision's level.
fn store_level(level: NotificationLevel) -> TabAttentionLevel {
    match level {
        NotificationLevel::Activity => TabAttentionLevel::Activity,
        NotificationLevel::Bell => TabAttentionLevel::Bell,
        NotificationLevel::Notification => TabAttentionLevel::Notification,
    }
}

/// The store's own shape of a core agent status.
fn store_agent_status(status: &CoreAgentStatus) -> StoreAgentStatus {
    StoreAgentStatus {
        agent: status.agent.clone(),
        activity: match status.activity {
            tterm_core::agents::status::AgentActivity::Processing => StoreAgentActivity::Processing,
            tterm_core::agents::status::AgentActivity::Waiting => StoreAgentActivity::Waiting,
        },
    }
}
