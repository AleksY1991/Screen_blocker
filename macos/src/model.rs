//! Drives the existing scheduler from the macOS app's main thread.
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Local, TimeZone};
use sb_core::calendar::{self, Call};
use sb_core::config::{Config, DEFAULT_TEXT};
use sb_core::schedule::{End, Event, Face, Hold, Inputs, Phase, Rules, Sched};
use sb_core::science;
use sb_core::state::State;

const CALENDAR_REFRESH: Duration = Duration::from_secs(300);
const MAX_CALENDAR_BYTES: u64 = 32 * 1024 * 1024;

pub enum Action {
    BreakNow,
    Snooze,
    Pause,
    Resume,
    /// Start on the cover of a finished break.
    Start,
    Emergency(String),
}

pub struct View {
    pub status: String,
    pub detail: String,
    pub badge: Option<String>,
    pub overlay: Option<Overlay>,
    pub can_snooze: bool,
    pub can_pause: bool,
    pub paused: bool,
    /// The pause menu item's title: the configured length, or "Resume".
    pub pause_title: String,
    pub beep: bool,
}

pub struct Overlay {
    pub remaining: String,
    pub back_at: String,
    pub card_title: String,
    pub card_body: String,
    pub exit_code: Option<String>,
    /// The break has run its length: the cover offers Start, not a clock.
    pub start: bool,
}

struct Badge {
    text: String,
    expires_at: Option<u64>,
}

pub struct Model {
    config_path: PathBuf,
    state_path: PathBuf,
    config_stamp: Option<SystemTime>,
    config: Config,
    config_error: bool,
    save_error: bool,
    sched: Sched,
    state: State,
    demo: bool,
    next_reload: u64,
    next_save: u64,
    calendar: Option<CalendarFeed>,
    badge: Option<Badge>,
    exit_code: Option<String>,
    /// The break ran out and the cover is waiting for Start.
    waiting: bool,
    _instance_lock: Option<File>,
}

impl Model {
    pub fn new(app_dir: PathBuf, demo: bool) -> io::Result<Self> {
        let config_path = app_dir.join("config.toml");
        let state_path = app_dir.join("state.toml");
        let instance_lock = if demo {
            None
        } else {
            fs::create_dir_all(&app_dir)?;
            Some(lock_instance(&app_dir)?)
        };
        let (config, config_error, config_stamp, state) = if demo {
            (Config::default(), false, None, State::default())
        } else {
            let stamp = modified(&config_path);
            let (config, config_error) = read_config(&config_path);
            let state = fs::read_to_string(&state_path)
                .map(|text| State::parse(&text))
                .unwrap_or_default();
            (
                config,
                config_error,
                stamp.or_else(|| modified(&config_path)),
                state,
            )
        };
        let rules = if demo { demo_rules() } else { config.rules() };
        let calendar = CalendarFeed::start(&config);
        let now = Local::now();
        let timestamp = unix_seconds(&now);
        let mut model = Self {
            config_path,
            state_path,
            config_stamp,
            config,
            config_error,
            save_error: false,
            sched: Sched::new(rules),
            state,
            demo,
            next_reload: timestamp + 5,
            next_save: timestamp + 30,
            calendar,
            badge: None,
            exit_code: None,
            waiting: false,
            _instance_lock: instance_lock,
        };
        if model.state.day == local_day(&now) {
            model.sched.restore_day(
                model.state.day,
                model.state.exits_used,
                model.state.day_screen_secs,
            );
            model.sched.since_long_secs = model.state.since_long_secs;
        }
        if model.state.break_until > timestamp {
            let events = model.sched.resume_break(model.state.break_until, timestamp);
            model.apply(events, timestamp);
        } else {
            model.state.break_until = 0;
        }

        Ok(model)
    }

    pub fn tick(&mut self, idle_secs: u32, locked: bool) -> View {
        self.tick_at(&Local::now(), idle_secs, locked)
    }

    fn tick_at(&mut self, local: &DateTime<Local>, idle_secs: u32, locked: bool) -> View {
        let now = unix_seconds(local);
        if !self.demo && now >= self.next_reload {
            self.next_reload = now + 5;
            self.reload_config();
        }
        if let Some(feed) = &mut self.calendar {
            feed.poll();
        }
        if self
            .badge
            .as_ref()
            .and_then(|badge| badge.expires_at)
            .is_some_and(|end| now >= end)
        {
            self.badge = None;
        }
        let event = self.event_span(now);
        let inputs = Inputs {
            now,
            day: local_day(local),
            idle_secs: if self.demo { 0 } else { idle_secs },
            locked: !self.demo && locked,
            // An active calendar event is the macOS call signal for the whole event.
            in_call: event.is_some_and(|(start, end)| start <= now && now < end),
            event,
            ..Inputs::default()
        };
        let events = self.sched.tick(&inputs);
        let beep = self.apply(events, now);
        if !self.demo && now >= self.next_save {
            self.save();
            self.next_save = now + 30;
        }
        self.view(now, beep)
    }

    pub fn action(&mut self, action: Action) -> View {
        self.action_at(action, unix_seconds(&Local::now()))
    }

    fn action_at(&mut self, action: Action, now: u64) -> View {
        let event = self.event_span(now);
        let events = match action {
            Action::BreakNow => self.sched.break_now(now),
            Action::Snooze => self.sched.snooze(now, event),
            Action::Pause => match self.pause_minutes() {
                Some(minutes) => self.sched.pause(now + u64::from(minutes) * 60),
                None => Vec::new(),
            },
            Action::Resume => {
                self.sched.resume();
                Vec::new()
            }
            Action::Start => self.sched.start(now),
            Action::Emergency(typed) => {
                if self
                    .exit_code
                    .as_ref()
                    .is_some_and(|expected| expected.eq_ignore_ascii_case(typed.trim()))
                {
                    self.sched.emergency_exit()
                } else {
                    Vec::new()
                }
            }
        };
        let beep = self.apply(events, now);
        self.view(now, beep)
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// The one pause length the menu offers: the shortest in the settings.
    fn pause_minutes(&self) -> Option<u32> {
        self.config.pause_choices().first().copied()
    }

    pub fn save(&mut self) {
        if self.demo {
            return;
        }
        // The first timer tick is what initializes a new day in the scheduler.
        if self.sched.day() != 0 {
            self.state.day = self.sched.day();
            self.state.exits_used = self.sched.exits_used();
            self.state.day_screen_secs = self.sched.day_screen_secs;
            self.state.since_long_secs = self.sched.since_long_secs;
        }
        self.save_error = write_state(&self.state_path, &self.state).is_err();
    }

    fn reload_config(&mut self) {
        let stamp = modified(&self.config_path);
        if stamp == self.config_stamp {
            return;
        }
        let (config, config_error) = read_config(&self.config_path);
        if self.config.calendar_ics_url != config.calendar_ics_url
            || self.config.calendar_all_events != config.calendar_all_events
        {
            self.calendar = CalendarFeed::start(&config);
        }
        self.config_stamp = stamp.or_else(|| modified(&self.config_path));
        self.sched.rules = config.rules();
        self.config = config;
        self.config_error = config_error;
    }

    fn next_call(&self, now: u64) -> Option<&Call> {
        let feed = self.calendar.as_ref()?;
        calendar::next_call(&feed.calls, now)
    }

    fn event_span(&self, now: u64) -> Option<(u64, u64)> {
        self.next_call(now).map(|call| (call.start, call.end))
    }

    fn warning_title(&self, now: u64) -> String {
        if let Phase::Warning { cap: Some(_), .. } = self.sched.phase {
            if let Some(call) = self.next_call(now) {
                return format!("Call at {}. Break in", local_time(call.start));
            }
        }
        if self.sched.long_due() {
            "Long break in".to_string()
        } else {
            "Break in".to_string()
        }
    }

    fn apply(&mut self, events: Vec<Event>, now: u64) -> bool {
        let mut beep = false;
        for event in events {
            match event {
                Event::Badge { units } => {
                    self.badge = Some(Badge {
                        text: format!("{} {units} min", self.warning_title(now)),
                        expires_at: Some(now + 8),
                    });
                    beep = true;
                }
                Event::Countdown { secs } => {
                    beep |= !self
                        .badge
                        .as_ref()
                        .is_some_and(|badge| badge.expires_at.is_none());
                    self.badge = Some(Badge {
                        text: format!("{} {}", self.warning_title(now), clock(secs)),
                        expires_at: None,
                    });
                }
                Event::BadgeHide => self.badge = None,
                Event::BreakStart { until, .. } => {
                    self.badge = None;
                    self.exit_code = (self.sched.exits_left() > 0).then(emergency_code);
                    self.state.break_until = until;
                    self.save();
                    beep = true;
                }
                Event::Ready => {
                    self.exit_code = None;
                    self.state.break_until = 0;
                    self.waiting = true;
                    self.save();
                    beep = true;
                }
                Event::BreakEnd(reason) => {
                    self.exit_code = None;
                    self.state.break_until = 0;
                    let waited = std::mem::take(&mut self.waiting);
                    match reason {
                        End::Done => {
                            self.state.breaks_done = self.state.breaks_done.saturating_add(1);
                            // The end-of-break sound already played when the break ran out.
                            beep |= !waited;
                        }
                        End::Emergency => {
                            let minutes = self
                                .sched
                                .rules
                                .exit_requeue_secs
                                .div_ceil(self.sched.rules.unit_secs);
                            self.badge = Some(Badge {
                                text: format!("Break returns in {minutes} min"),
                                expires_at: Some(now + 6),
                            });
                        }
                        End::ForEvent => {
                            self.badge = Some(Badge {
                                text: "Call starts soon. Break postponed".to_string(),
                                expires_at: Some(now + 6),
                            });
                        }
                    }
                    self.save();
                }
                Event::Snoozed { secs } => {
                    let units = secs.div_ceil(self.sched.rules.unit_secs);
                    self.badge = Some(Badge {
                        text: format!("Break moved. Now in {units} min"),
                        expires_at: Some(now + 4),
                    });
                }
                Event::Hold(_) | Event::Release | Event::Reset => {}
            }
        }
        beep && self.config.sound
    }

    fn view(&self, now: u64, beep: bool) -> View {
        let unit = self.sched.rules.unit_secs;
        let kind = if self.sched.long_due() {
            "Long break"
        } else {
            "Break"
        };
        let face = self.sched.face(now);
        let (status, mut detail) = match face {
            Face::Working { to_break } => {
                let left = to_break.div_ceil(unit);
                (format!("{left}m"), format!("{kind} in {left} min"))
            }
            Face::Away { .. } => ("–".to_string(), "Away from the screen".to_string()),
            Face::Warning { left } => (clock(left), format!("{kind} in {}", clock(left))),
            Face::Break { left, .. } => (clock(left), format!("Break · {} left", clock(left))),
            Face::Ready => (
                "Ready".to_string(),
                "Break over · press Start to begin".to_string(),
            ),
            Face::Held(why) => {
                let reason = match why {
                    Hold::Calendar | Hold::Call => "a calendar event",
                    Hold::Presenting => "a presentation",
                };
                ("Hold".to_string(), format!("Break held for {reason}"))
            }
            Face::Paused { left } => (
                "Pause".to_string(),
                format!("Paused for {} more min", left.div_ceil(60)),
            ),
        };
        let hours = self.sched.day_screen_secs as f32 / 3600.0;
        if self.config.daily_load_hours > 0.0 && hours >= self.config.daily_load_hours {
            detail.push_str(&format!(" · {hours:.1} h on task today"));
        }
        if self.config_error {
            detail.push_str(" · Using default settings");
        }
        if self.calendar.as_ref().is_some_and(|feed| feed.failed) {
            detail.push_str(" · Calendar feed unavailable");
        }
        if self.save_error {
            detail.push_str(" · Could not save progress");
        }

        let overlay = match self.sched.phase {
            Phase::Break { until, .. } => {
                let card = science::card(self.state.breaks_done as usize);
                Some(Overlay {
                    remaining: clock(until.saturating_sub(now) as u32),
                    back_at: format!("Back at {}", local_time(until)),
                    card_title: card.claim.to_string(),
                    card_body: format!("{}\n{}", card.detail, card.source),
                    exit_code: self
                        .exit_code
                        .clone()
                        .filter(|_| self.sched.exits_left() > 0),
                    start: false,
                })
            }
            Phase::Ready { .. } => {
                let card = science::card(self.state.breaks_done as usize);
                let next = self.sched.rules.work_secs.div_ceil(unit.max(1));
                Some(Overlay {
                    remaining: "Ready".to_string(),
                    back_at: format!("Break over · the next {next} min start when you do"),
                    card_title: card.claim.to_string(),
                    card_body: format!("{}\n{}", card.detail, card.source),
                    exit_code: None,
                    start: true,
                })
            }
            _ => None,
        };
        let paused = matches!(face, Face::Paused { .. });
        let pause_minutes = self.pause_minutes();
        let pause_title = match pause_minutes {
            _ if paused => "Resume".to_string(),
            Some(1) => "Pause for 1 Minute".to_string(),
            Some(minutes) => format!("Pause for {minutes} Minutes"),
            None => "Pause".to_string(),
        };
        View {
            status,
            detail,
            badge: self.badge.as_ref().map(|badge| badge.text.clone()),
            can_pause: overlay.is_none() && (paused || pause_minutes.is_some()),
            overlay,
            can_snooze: self.sched.can_snooze(now, self.event_span(now)),
            paused,
            pause_title,
            beep,
        }
    }
}

fn lock_instance(app_dir: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(app_dir.join("app.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Screen Blocker is already running.",
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|data| data.modified()).ok()
}

fn read_config(path: &Path) -> (Config, bool) {
    let text = match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => file
                    .write_all(DEFAULT_TEXT.as_bytes())
                    .map(|()| DEFAULT_TEXT.to_string()),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    fs::read_to_string(path)
                }
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    };
    match text {
        Ok(text) => {
            let (config, error) = Config::parse(&text);
            (config, error.is_some())
        }
        Err(_) => (Config::default(), true),
    }
}

fn write_state(path: &Path, state: &State) -> io::Result<()> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), nonce));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = file
        .write_all(state.to_text().as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn unix_seconds(now: &DateTime<Local>) -> u64 {
    now.timestamp().max(0) as u64
}

fn local_day(now: &DateTime<Local>) -> u32 {
    now.year() as u32 * 372 + now.month() * 31 + now.day()
}

fn local_time(unix: u64) -> String {
    Local.timestamp_opt(unix as i64, 0).single().map_or_else(
        || "--:--".to_string(),
        |time| time.format("%H:%M").to_string(),
    )
}

fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn demo_rules() -> Rules {
    Rules {
        unit_secs: 4,
        work_secs: 26,
        warn_at_secs: vec![20, 12, 4],
        countdown_secs: 10,
        rest_min_secs: 10,
        rest_max_secs: 10,
        snooze_secs: 20,
        exit_requeue_secs: 10,
        // The demo runs unattended, so its break ends by itself.
        wait_for_start: false,
        ..Rules::default()
    }
}

fn emergency_code() -> String {
    // An intentional typing hurdle. Skip characters that are hard to distinguish.
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut value = (nanos as u64 ^ u64::from(std::process::id()).rotate_left(32)) | 1;
    (0..6)
        .map(|_| {
            value ^= value << 13;
            value ^= value >> 7;
            value ^= value << 17;
            char::from(ALPHABET[(value % ALPHABET.len() as u64) as usize])
        })
        .collect()
}

struct CalendarFeed {
    updates: Receiver<Option<Vec<Call>>>,
    // Dropping this sender wakes the refresh thread, including on settings reload.
    _stop: Sender<()>,
    calls: Vec<Call>,
    failed: bool,
}

impl CalendarFeed {
    fn start(config: &Config) -> Option<Self> {
        let url = config.calendar_ics_url.trim().to_string();
        if url.is_empty() {
            return None;
        }
        let all_events = config.calendar_all_events;
        let (send, updates) = mpsc::channel();
        let (stop, cancel) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("screen-blocker-calendar".to_string())
            .spawn(move || loop {
                let calls = fetch_calendar(&url).ok().map(|data| {
                    let now = Local::now();
                    let timestamp = unix_seconds(&now);
                    calendar::calls(
                        &String::from_utf8_lossy(&data),
                        timestamp.saturating_sub(3600),
                        timestamp + 36 * 3600,
                        all_events,
                        now.offset().local_minus_utc(),
                    )
                });
                if send.send(calls).is_err()
                    || !matches!(
                        cancel.recv_timeout(CALENDAR_REFRESH),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                {
                    break;
                }
            });
        Some(Self {
            updates,
            _stop: stop,
            calls: Vec::new(),
            failed: worker.is_err(),
        })
    }

    fn poll(&mut self) {
        for update in self.updates.try_iter() {
            self.failed = update.is_none();
            if let Some(calls) = update {
                self.calls = calls;
            }
        }
    }
}

fn fetch_calendar(url: &str) -> io::Result<Vec<u8>> {
    let url = if let Some(rest) = url.strip_prefix("webcal://") {
        format!("https://{rest}")
    } else {
        url.to_string()
    };
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.len() > 8192
        || url.chars().any(char::is_control)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid calendar URL",
        ));
    }

    // Read the private feed URL on stdin. It never appears in curl's arguments.
    let escaped = url.replace('\\', "\\\\").replace('"', "\\\"");
    let input = format!("url = \"{escaped}\"\n");
    let mut child = Command::new("/usr/bin/curl")
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "4",
            "--max-time",
            "20",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=https",
            "--globoff",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .expect("piped calendar stdin")
        .write_all(input.as_bytes());
    let mut data = Vec::new();
    let read = write.and_then(|()| {
        child
            .stdout
            .take()
            .expect("piped calendar stdout")
            .take(MAX_CALENDAR_BYTES + 1)
            .read_to_end(&mut data)
    });
    if read.is_err() || data.len() as u64 > MAX_CALENDAR_BYTES {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if !status.success() || data.len() as u64 > MAX_CALENDAR_BYTES {
        return Err(io::Error::other("Calendar request failed"));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            Self(std::env::temp_dir().join(format!(
                "screen-blocker-test-{name}-{}-{nonce}",
                std::process::id()
            )))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            for name in ["config.toml", "state.toml", "app.lock"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn demo_countdown_and_early_exit_leave_no_files() {
        let directory = TestDir::new("demo");
        let mut model = Model::new(directory.0.clone(), true).unwrap();
        let start = Local::now();
        let now = unix_seconds(&start);
        let initial = model.tick_at(&start, 0, false);
        assert!(initial.detail.starts_with("Break in"));
        assert!(!initial.status.is_empty());
        assert!(model.action_at(Action::Pause, now).paused);
        assert!(!model.action_at(Action::Resume, now).paused);

        let warning = model.action_at(Action::BreakNow, now);
        assert_eq!(warning.badge.as_deref(), Some("Break in 0:05"));
        assert!(warning.can_snooze && warning.beep);
        let snoozed = model.action_at(Action::Snooze, now);
        assert!(!snoozed.can_snooze);
        assert!(snoozed.badge.unwrap().starts_with("Break moved"));
        model.action_at(Action::BreakNow, now);
        assert!(
            !model
                .tick_at(&(start + TimeDelta::seconds(1)), 0, false)
                .beep
        );
        let cover = model
            .tick_at(&(start + TimeDelta::seconds(5)), 0, false)
            .overlay
            .unwrap();
        assert_eq!(cover.remaining, "0:10");
        assert!(cover.back_at.starts_with("Back at "));
        assert!(!cover.card_title.is_empty() && !cover.card_body.is_empty());
        let code = cover.exit_code.unwrap();
        assert!(model
            .action_at(Action::Emergency("wrong".to_string()), now + 5)
            .overlay
            .is_some());
        assert!(model
            .action_at(Action::Emergency(code.to_ascii_lowercase()), now + 5)
            .overlay
            .is_none());
        model.save();
        assert!(!directory.0.exists());
    }

    #[test]
    fn resumes_a_break_and_keeps_the_emergency_budget_across_launches() {
        let directory = TestDir::new("resume");
        let mut first = Model::new(directory.0.clone(), false).unwrap();
        assert!(first.config_path().is_file());
        let start = Local::now();
        let now = unix_seconds(&start);
        first.tick_at(&start, 0, false);
        first.action_at(Action::BreakNow, now);
        let cover = first
            .tick_at(&(start + TimeDelta::seconds(5)), 0, false)
            .overlay;
        assert!(cover.is_some());
        let duplicate = Model::new(directory.0.clone(), false).err().unwrap();
        assert_eq!(duplicate.kind(), io::ErrorKind::AlreadyExists);
        // The demo is deliberately independent of the live app's lock.
        assert!(Model::new(directory.0.clone(), true).is_ok());
        drop(first);

        let mut resumed = Model::new(directory.0.clone(), false).unwrap();
        let overlay = resumed.tick(0, false).overlay.unwrap();
        let code = overlay.exit_code.unwrap();
        assert!(resumed.action(Action::Emergency(code)).overlay.is_none());
        let state = State::parse(&fs::read_to_string(directory.0.join("state.toml")).unwrap());
        assert_eq!(state.break_until, 0);
        assert_eq!(state.exits_used, 1);
    }

    #[test]
    fn scheduled_call_remains_protected_after_the_missing_call_grace_period() {
        let directory = TestDir::new("calendar");
        let mut model = Model::new(directory.0.clone(), false).unwrap();
        let (updates_sender, updates) = mpsc::channel();
        let (stop, _cancel) = mpsc::channel();
        model.calendar = Some(CalendarFeed {
            updates,
            _stop: stop,
            calls: Vec::new(),
            failed: false,
        });
        let start = Local::now();
        let now = unix_seconds(&start);
        updates_sender
            .send(Some(vec![Call {
                start: now - 600,
                end: now + 600,
                title: String::from("Configured call"),
            }]))
            .unwrap();
        model.sched.screen_secs = model.sched.rules.work_secs;
        let view = model.tick_at(&start, 0, false);
        assert_eq!(view.status, "Hold");
        assert_eq!(view.detail, "Break held for a calendar event");
        assert!(view.overlay.is_none());
    }

    #[test]
    fn reloads_existing_toml_settings_without_resetting_the_scheduler() {
        let directory = TestDir::new("settings");
        let mut model = Model::new(directory.0.clone(), false).unwrap();
        let start = Local::now();
        assert_eq!(model.tick_at(&start, 0, false).status, "40m");

        let mut settings = File::create(model.config_path()).unwrap();
        settings
            .write_all(b"work_minutes = 90\nsound = false\n")
            .unwrap();
        settings
            .set_modified(SystemTime::now() + Duration::from_secs(1))
            .unwrap();
        drop(settings);

        let changed = model.tick_at(&(start + TimeDelta::seconds(5)), 0, false);
        assert_eq!(changed.status, "90m");
        assert_eq!(model.sched.screen_secs, 5);
        assert!(!model.action(Action::BreakNow).beep);
    }

    #[test]
    fn a_finished_break_keeps_the_cover_until_start_is_pressed() {
        let directory = TestDir::new("start");
        let mut model = Model::new(directory.0.clone(), false).unwrap();
        let start = Local::now();
        let now = unix_seconds(&start);
        model.tick_at(&start, 0, false);
        model.action_at(Action::BreakNow, now);
        let at = |secs: i64| start + TimeDelta::seconds(secs);
        // Five seconds of countdown, then the 300 s minimum break.
        let cover = model.tick_at(&at(5), 0, false).overlay.unwrap();
        assert!(!cover.start && cover.exit_code.is_some());
        assert!(model.tick_at(&at(304), 0, false).overlay.is_some_and(|cover| !cover.start));

        let over = model.tick_at(&at(305), 0, false);
        assert_eq!(over.status, "Ready");
        assert!(over.beep && !over.can_pause);
        let cover = over.overlay.unwrap();
        assert!(cover.start && cover.exit_code.is_none());
        assert_eq!(cover.remaining, "Ready");
        assert!(cover.back_at.contains("the next 40 min"));

        // Ten idle minutes later the cover is still there and nothing was counted.
        let waiting = model.tick_at(&at(905), 0, false);
        assert!(waiting.overlay.is_some_and(|cover| cover.start));
        assert_eq!(model.sched.screen_secs, 0);

        let started = model.action_at(Action::Start, now + 905);
        assert!(started.overlay.is_none() && !started.beep);
        assert_eq!(started.status, "40m");
        assert_eq!(model.tick_at(&at(906), 0, false).status, "40m");
        assert_eq!(model.sched.screen_secs, 1);
        let state = State::parse(&fs::read_to_string(directory.0.join("state.toml")).unwrap());
        assert_eq!((state.break_until, state.breaks_done), (0, 1));
    }

    #[test]
    fn the_pause_item_follows_the_settings() {
        let directory = TestDir::new("pause");
        let mut model = Model::new(directory.0.clone(), false).unwrap();
        let start = Local::now();
        let now = unix_seconds(&start);
        let shipped = model.tick_at(&start, 0, false);
        assert_eq!(shipped.pause_title, "Pause for 30 Minutes");
        assert!(shipped.can_pause);

        let rewrite = |model: &Model, text: &[u8], stamp_secs: u64| {
            let mut settings = File::create(model.config_path()).unwrap();
            settings.write_all(text).unwrap();
            settings
                .set_modified(SystemTime::now() + Duration::from_secs(stamp_secs))
                .unwrap();
        };

        rewrite(&model, b"pause_minutes = [45, 10]\n", 1);
        let shortest = model.tick_at(&(start + TimeDelta::seconds(5)), 0, false);
        assert_eq!(shortest.pause_title, "Pause for 10 Minutes");
        let paused = model.action_at(Action::Pause, now + 5);
        assert!(paused.paused && paused.can_pause);
        assert_eq!(paused.pause_title, "Resume");
        assert!(paused.detail.starts_with("Paused for 10 more min"));
        model.action_at(Action::Resume, now + 5);

        rewrite(&model, b"pause_minutes = []\n", 2);
        let off = model.tick_at(&(start + TimeDelta::seconds(10)), 0, false);
        assert_eq!(off.pause_title, "Pause");
        assert!(!off.can_pause);
        assert!(!model.action_at(Action::Pause, now + 10).paused);
    }
}
