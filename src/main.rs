#![cfg_attr(not(test), windows_subsystem = "windows")]

mod badge;
mod cover;
mod feed;
mod paint;
mod signals;
mod store;
mod tray;

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage, MSG, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL, WM_CONTEXTMENU, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPED,
};

use sb_core::config::Config;
use sb_core::icon::{AMBER, BLUE, GREEN, GREY, RED};
use sb_core::schedule::{End, Event, Face, Hold, Inputs, Phase, Rules, Sched};
use sb_core::science;
use sb_core::state::State;

use badge::Badge;
use feed::Feed;
use paint::{wide, BadgeView, Canvas, CoverView};
use tray::Tray;

const TIMER_ID: usize = 1;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

// ------------------------------------------------------------- views ----

fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn minutes_badge(title: &str, units: u32, button: Option<String>) -> BadgeView {
    BadgeView { title: title.to_string(), big: format!("{units} min"), urgent: false, button }
}

fn countdown_badge(title: &str, secs: u32, button: Option<String>) -> BadgeView {
    BadgeView { title: title.to_string(), big: clock(secs), urgent: secs <= 10, button }
}

fn span(secs: u32) -> String {
    if secs >= 60 {
        format!("{} min", secs.div_ceil(60))
    } else {
        format!("{secs} s")
    }
}

/// What the break screen needs to know about the break.
struct BreakFacts<'a> {
    left: u32,
    total: u32,
    back_at: &'a str,
    on_task: u32,
    /// Minutes of screen time between long breaks, when this break is one.
    long_every: Option<u32>,
    /// Hours on task today and the load line, once the line is passed.
    load: Option<(f32, f32)>,
}

fn cover_view(b: &BreakFacts, card: &science::Card, exit: String) -> CoverView {
    let why = match b.long_every {
        Some(minutes) => format!("long break, due after every {minutes} min on task"),
        None => format!("{} of rest earned by {} on task", span(b.total), span(b.on_task)),
    };
    let note = match b.load {
        Some((today, line)) => format!("Today {today:.1} h on task. Past {line:.1} h, {}", science::LOAD_NOTE),
        None => String::new(),
    };
    CoverView {
        time: clock(b.left),
        sub: format!("back at {}   \u{b7}   {why}", b.back_at),
        note,
        protocol: science::PROTOCOL.to_string(),
        claim: card.claim.to_string(),
        detail: card.detail.to_string(),
        source: card.source.to_string(),
        exit,
        button: None,
    }
}

/// The break screen once the break has run its length: it stays up, with a
/// Start button, until the user begins the next `work_secs` of screen time.
fn ready_view(work_secs: u32, card: &science::Card) -> CoverView {
    CoverView {
        time: String::from("Ready"),
        sub: format!("Break over   \u{b7}   the next {} start when you do", span(work_secs)),
        note: String::new(),
        protocol: String::new(),
        claim: card.claim.to_string(),
        detail: card.detail.to_string(),
        source: card.source.to_string(),
        exit: String::from("Click Start or press Enter"),
        button: Some(String::from("Start")),
    }
}

fn exit_line(code: &str, left: u32) -> String {
    if code.is_empty() {
        String::from("No emergency exits left today")
    } else {
        format!("Emergency exit: type {code}   \u{b7}   {left} left today")
    }
}

/// One fast cycle for `--demo`: a "minute" lasts 4 s, the break 10 s.
fn demo_rules() -> Rules {
    Rules {
        unit_secs: 4,
        work_secs: 26,
        warn_at_secs: vec![20, 12, 4],
        countdown_secs: 10,
        rest_min_secs: 10,
        rest_max_secs: 10,
        snooze_secs: 20,
        // The demo runs unattended and ends itself when the break does.
        wait_for_start: false,
        ..Rules::default()
    }
}

fn random_code() -> String {
    // No 0/O or 1/I: the code is read off a screen and typed blind.
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let mut x = (nanos ^ unsafe { GetTickCount64() }.rotate_left(32)) | 1;
    (0..6)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ALPHABET[(x % ALPHABET.len() as u64) as usize] as char
        })
        .collect()
}

fn open(path: &Path) {
    let file = wide(&path.display().to_string());
    let verb = wide("open");
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

// --------------------------------------------------------------- app ----

struct App {
    hwnd: HWND,
    demo: bool,
    cfg: Config,
    cfg_stamp: Option<SystemTime>,
    cfg_error: Option<String>,
    sched: Sched,
    tray: Tray,
    badge: Badge,
    cal: Option<Feed>,
    locked: bool,
    ticks: u64,
    /// "mic in use by Zoom.exe" while a call is live.
    call: Option<String>,
    /// Next or ongoing calendar call: start, end, title.
    event: Option<(u64, u64, String)>,
    after_hold: bool,
    state: State,
    exit_code: String,
    on_task_at_break: u32,
    /// When the break ran out and the cover began waiting for Start.
    waiting_since: Option<u64>,
    quit: bool,
    /// Demo only: which proof screenshots have been taken (badge, cover).
    shots: (bool, bool),
}

impl App {
    fn new(hwnd: HWND, demo: bool) -> App {
        let (cfg, cfg_error) = if demo { (Config::default(), None) } else { store::load_config() };
        let rules = if demo { demo_rules() } else { cfg.rules() };
        let cal = if demo { None } else { Feed::start(&cfg.calendar_ics_url, cfg.calendar_all_events) };
        let badge = Badge::create(hwnd, &cfg.badge_corner);
        App {
            hwnd,
            demo,
            cfg_stamp: store::config_modified(),
            cfg,
            cfg_error,
            sched: Sched::new(rules),
            tray: Tray::new(hwnd),
            badge,
            cal,
            locked: false,
            ticks: 0,
            call: None,
            event: None,
            after_hold: false,
            state: if demo { State::default() } else { store::load_state() },
            exit_code: String::new(),
            on_task_at_break: 0,
            waiting_since: None,
            quit: false,
            shots: (false, false),
        }
    }

    /// Demo only: saves what is really on screen, once for the countdown badge
    /// and once for the cover across every monitor.
    fn demo_shots(&mut self, now: u64) {
        let dir = store::app_dir();
        match self.sched.phase {
            Phase::Warning { deadline, .. } if !self.shots.0 => {
                let left = deadline.saturating_sub(now) as u32;
                if left + 2 <= self.sched.rules.countdown_secs {
                    self.shots.0 = true;
                    let saved = paint::grab_screen(&self.badge.rect()).save_png(&dir.join("demo-badge.png"));
                    store::log(&format!("screenshot of the badge at {left} s: {}", if saved.is_ok() { "saved" } else { "failed" }));
                }
            }
            Phase::Break { until, total } if !self.shots.1 => {
                let left = until.saturating_sub(now) as u32;
                if left + 3 <= total {
                    self.shots.1 = true;
                    let all = unsafe {
                        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
                        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
                    };
                    let saved = paint::grab_screen(&all).save_png(&dir.join("demo-cover.png"));
                    store::log(&format!(
                        "screenshot of all {} monitors ({} x {} px) at {left} s: {}",
                        cover::monitors().len(),
                        all.right - all.left,
                        all.bottom - all.top,
                        if saved.is_ok() { "saved" } else { "failed" }
                    ));
                }
            }
            _ => {}
        }
    }

    fn start(&mut self) {
        self.tray.add();
        let r = &self.sched.rules;
        store::log(&format!(
            "start{}: break after {} s on task, rest 1:{}, warnings at {:?} s, countdown {} s",
            if self.demo { " (demo)" } else { "" },
            r.work_secs,
            r.rest_ratio,
            r.warn_at_secs,
            r.countdown_secs
        ));
        if let Some(e) = &self.cfg_error {
            store::log(&format!("config error, defaults in use: {e}"));
        }
        let now = signals::unix_now();
        if !self.demo {
            if self.state.day == signals::local_day() {
                self.sched.restore_day(self.state.day, self.state.exits_used, self.state.day_screen_secs);
                self.sched.since_long_secs = self.state.since_long_secs;
            }
            if self.state.break_until > now {
                store::log("resuming the break that was running when the app stopped");
                let events = self.sched.resume_break(self.state.break_until, now);
                self.apply(events, now);
            }
        }
        self.refresh(now);
    }

    fn event_span(&self) -> Option<(u64, u64)> {
        self.event.as_ref().map(|(s, e, _)| (*s, *e))
    }

    fn inputs(&mut self, now: u64) -> Inputs {
        if self.demo {
            return Inputs { now, day: 1, ..Inputs::default() };
        }
        if self.ticks.is_multiple_of(2) {
            self.call = signals::capture_in_use(&self.cfg.ignore_mic_apps);
        }
        self.event = self.cal.as_ref().and_then(|c| c.next(now));
        Inputs {
            now,
            day: signals::local_day(),
            idle_secs: signals::idle_secs(),
            locked: self.locked,
            in_call: self.call.is_some(),
            presenting: signals::presenting(),
            video: signals::video_playing(),
            event: self.event_span(),
        }
    }

    fn tick(&mut self) {
        self.ticks += 1;
        let now = signals::unix_now();
        if !self.demo && self.ticks.is_multiple_of(5) {
            self.reload_config();
        }
        let inp = self.inputs(now);
        let events = self.sched.tick(&inp);
        self.apply(events, now);
        self.badge.tick(now);
        self.refresh(now);
        if self.demo {
            self.demo_shots(now);
        }
        if !self.demo && self.ticks.is_multiple_of(30) {
            self.save_state();
        }
    }

    fn unit(&self) -> u32 {
        self.sched.rules.unit_secs.max(1)
    }

    fn snooze_button(&self, now: u64) -> Option<String> {
        self.sched
            .can_snooze(now, self.event_span())
            .then(|| format!("+{} min", self.sched.rules.snooze_secs / self.unit()))
    }

    fn warn_title(&self) -> String {
        if let (Phase::Warning { cap: Some(_), .. }, Some((start, _, _))) = (&self.sched.phase, &self.event) {
            return format!("Call at {}. Break in", signals::local_hm(*start));
        }
        String::from(if self.after_hold {
            "Call over. Break in"
        } else if self.sched.long_due() {
            "Long break in"
        } else {
            "Break in"
        })
    }

    fn hold_text(&self, why: Hold) -> String {
        match why {
            Hold::Call => self.call.clone().unwrap_or_else(|| String::from("call")),
            Hold::Presenting => String::from("presentation mode"),
            Hold::Calendar => match &self.event {
                Some((s, e, _)) => format!("call {}-{}", signals::local_hm(*s), signals::local_hm(*e)),
                None => String::from("calendar"),
            },
        }
    }

    fn beep(&self, end: bool) {
        if self.cfg.sound {
            unsafe { MessageBeep(if end { 0x40 } else { 0 }) };
        }
    }

    fn apply(&mut self, events: Vec<Event>, now: u64) {
        for event in events {
            match event {
                Event::Badge { units } => {
                    let view = minutes_badge(&self.warn_title(), units, self.snooze_button(now));
                    self.badge.show(view, Some(now + 8));
                    self.beep(false);
                    store::log(&format!("warning: break in {units} min"));
                }
                Event::Countdown { secs } => {
                    let view = countdown_badge(&self.warn_title(), secs, self.snooze_button(now));
                    self.badge.show(view, None);
                    if secs == self.sched.rules.countdown_secs {
                        self.beep(false);
                        store::log(&format!("countdown: break in {secs} s"));
                    }
                }
                Event::BadgeHide => {
                    self.badge.hide();
                    if !matches!(self.sched.phase, Phase::Warning { .. }) {
                        self.after_hold = false;
                    }
                }
                Event::BreakStart { until, total } => self.start_break(until, total, now),
                Event::Ready => self.break_over(now),
                Event::BreakEnd(end) => self.end_break(end, now),
                Event::Hold(why) => store::log(&format!("break held: {}", self.hold_text(why))),
                Event::Release => {
                    self.after_hold = matches!(self.sched.phase, Phase::Warning { .. });
                    store::log("hold released");
                }
                Event::Reset => store::log("cycle reset: enough time away"),
                Event::Snoozed { secs } => {
                    let view = minutes_badge("Break moved. Now in", secs.div_ceil(self.unit()), None);
                    self.badge.show(view, Some(now + 4));
                    store::log(&format!("snoozed: break in {secs} s"));
                }
            }
        }
    }

    fn cover_now(&self, now: u64) -> CoverView {
        if matches!(self.sched.phase, Phase::Ready { .. }) {
            return ready_view(self.sched.rules.work_secs, science::card(self.state.breaks_done as usize));
        }
        let (left, total, until) = match self.sched.phase {
            Phase::Break { until, total } => (until.saturating_sub(now) as u32, total, until),
            _ => (0, 0, now),
        };
        let exit = if self.demo {
            String::from("Demo run. Esc ends it.")
        } else {
            exit_line(&self.exit_code, self.sched.exits_left())
        };
        let rules = &self.sched.rules;
        let long = rules.long_every_secs > 0 && total >= rules.long_rest_secs;
        let facts = BreakFacts {
            left,
            total,
            back_at: &signals::local_hm(until),
            on_task: self.on_task_at_break,
            long_every: long.then_some(rules.long_every_secs / 60),
            load: self.load_passed(),
        };
        cover_view(&facts, science::card(self.state.breaks_done as usize), exit)
    }

    /// Hours on task today and the load line, once the line is passed.
    fn load_passed(&self) -> Option<(f32, f32)> {
        let today = self.sched.day_screen_secs as f32 / 3600.0;
        let line = self.cfg.daily_load_hours;
        (!self.demo && line > 0.0 && today >= line).then_some((today, line))
    }

    fn start_break(&mut self, until: u64, total: u32, now: u64) {
        self.after_hold = false;
        self.badge.hide();
        self.on_task_at_break = self.sched.screen_secs;
        self.exit_code = if self.sched.exits_left() > 0 && !self.demo { random_code() } else { String::new() };
        cover::show(self.hwnd, self.cover_now(now), &self.exit_code, self.demo);
        self.state.break_until = until;
        self.save_state();
        self.beep(false);
        store::log(&format!("break start: {total} s of rest after {} s on task", self.on_task_at_break));
    }

    /// The break has run its length. The cover stays up, now with a Start
    /// button, and nothing is counted until the user clicks it.
    fn break_over(&mut self, now: u64) {
        self.state.break_until = 0;
        self.exit_code.clear();
        self.waiting_since = Some(now);
        let view = self.cover_now(now);
        if cover::shown() {
            cover::ready(view);
        } else {
            cover::show(self.hwnd, view, "", self.demo);
        }
        self.save_state();
        self.beep(true);
        store::log("break done: waiting for Start");
    }

    /// Start was clicked on the waiting cover.
    fn start_cycle(&mut self) {
        let now = signals::unix_now();
        let events = self.sched.start(now);
        self.apply(events, now);
        self.refresh(now);
    }

    fn end_break(&mut self, end: End, now: u64) {
        cover::hide();
        self.state.break_until = 0;
        self.exit_code.clear();
        let waited = self.waiting_since.take();
        match end {
            End::Done => {
                self.state.breaks_done += 1;
                match waited {
                    // The end-of-break sound already played when the break ran out.
                    Some(since) => store::log(&format!("started by the user after {} s of waiting", now.saturating_sub(since))),
                    None => {
                        store::log("break done");
                        self.beep(true);
                    }
                }
                if self.demo {
                    self.quit = true;
                }
            }
            End::Emergency => {
                store::log(&format!("break ended with the emergency code; {} left today", self.sched.exits_left()));
                let back = self.sched.rules.exit_requeue_secs.div_ceil(self.unit());
                self.badge.show(minutes_badge("Break returns in", back, None), Some(now + 6));
            }
            End::ForEvent => {
                store::log("break lifted for a calendar call; the rest is owed");
                let view = BadgeView {
                    title: String::from("Call starts soon"),
                    big: String::from("Rest later"),
                    urgent: false,
                    button: None,
                };
                self.badge.show(view, Some(now + 6));
            }
        }
        self.save_state();
    }

    /// Tray icon, tooltip and, during a break, the cover clock.
    fn refresh(&mut self, now: u64) {
        let unit = self.unit();
        let face = self.sched.face(now);
        let on_task = self.sched.screen_secs / 60;
        let today = self.sched.day_screen_secs as f32 / 3600.0;
        let load = match self.load_passed() {
            Some((today, line)) => format!("today {today:.1} h, past the {line:.1} h line"),
            None => format!("today {today:.1} h"),
        };
        let kind = if self.sched.long_due() { "Long break" } else { "Break" };

        let (label, color, mut tip) = match &face {
            Face::Working { to_break } => {
                let m = to_break.div_ceil(unit).min(99);
                let color = if *to_break <= unit {
                    RED
                } else if *to_break <= 5 * unit {
                    AMBER
                } else {
                    GREEN
                };
                (m.to_string(), color, format!("{kind} in {m} min \u{b7} on task {on_task} min \u{b7} {load}"))
            }
            Face::Away { .. } => (String::from("-"), GREY, format!("Away \u{b7} on task {on_task} min \u{b7} {load}")),
            Face::Warning { left } => {
                let color = if *left <= unit { RED } else { AMBER };
                (left.div_ceil(unit).min(99).to_string(), color, format!("{kind} in {}", clock(*left)))
            }
            Face::Break { left, .. } => {
                (left.div_ceil(unit).min(99).to_string(), GREY, format!("Break: {} left", clock(*left)))
            }
            Face::Ready => (String::from("-"), GREY, String::from("Break over \u{b7} click Start on the break screen")),
            Face::Held(why) => {
                let label = if *why == Hold::Presenting { "P" } else { "C" };
                let tip = format!("Break held: {} \u{b7} on task {on_task} min", self.hold_text(*why));
                (String::from(label), BLUE, tip)
            }
            Face::Paused { left } => {
                let tip = format!("Paused for {} more min \u{b7} on task {on_task} min", left.div_ceil(60));
                (String::from("|"), GREY, tip)
            }
        };
        if let (Face::Working { .. }, Some((start, _, _))) = (&face, &self.event) {
            if *start > now {
                tip.push_str(&format!(" \u{b7} call {}", signals::local_hm(*start)));
            }
        }
        if self.cfg_error.is_some() {
            tip = format!("CONFIG ERROR, defaults in use \u{b7} {tip}");
        }
        self.tray.set(&label, color, &tip);

        if cover::shown() {
            cover::update(self.cover_now(now));
            cover::stay_on_top();
        }
    }

    fn snooze(&mut self) {
        let now = signals::unix_now();
        let events = self.sched.snooze(now, self.event_span());
        self.apply(events, now);
        self.refresh(now);
    }

    fn emergency_exit(&mut self) {
        let now = signals::unix_now();
        let events = self.sched.emergency_exit();
        self.apply(events, now);
        self.refresh(now);
    }

    /// Left click on the tray icon: say where things stand.
    fn show_status(&mut self) {
        let now = signals::unix_now();
        let unit = self.unit();
        let view = match self.sched.face(now) {
            Face::Working { to_break } => minutes_badge("Next break in", to_break.div_ceil(unit), None),
            Face::Away { to_break } => minutes_badge("Away. Next break in", to_break.div_ceil(unit), None),
            Face::Paused { left } => minutes_badge("Paused for", left.div_ceil(60), None),
            Face::Held(why) => BadgeView {
                title: format!("Break held: {}", self.hold_text(why)),
                big: String::from("After the call"),
                urgent: false,
                button: None,
            },
            Face::Warning { .. } | Face::Break { .. } | Face::Ready => return,
        };
        self.badge.show(view, Some(now + 4));
    }

    /// Runs a tray menu command. Returns true when the app should quit.
    fn command(&mut self, cmd: usize) -> bool {
        let now = signals::unix_now();
        match cmd {
            tray::CMD_BREAK_NOW => {
                store::log("menu: break now");
                let events = self.sched.break_now(now);
                self.apply(events, now);
            }
            cmd if cmd > tray::CMD_PAUSE => {
                let minutes = (cmd - tray::CMD_PAUSE) as u64;
                store::log(&format!("menu: pause {minutes} min"));
                let events = self.sched.pause(now + minutes * 60);
                self.apply(events, now);
            }
            tray::CMD_RESUME => {
                store::log("menu: resume");
                self.sched.resume();
            }
            tray::CMD_SETTINGS => open(&store::config_path()),
            tray::CMD_EVIDENCE => {
                let path = store::app_dir().join("evidence.txt");
                let _ = std::fs::write(&path, science::report());
                open(&path);
            }
            tray::CMD_LOG => open(&store::log_path()),
            tray::CMD_AUTOSTART => tray::set_autostart(!tray::autostart_enabled()),
            tray::CMD_QUIT => return true,
            _ => {}
        }
        self.refresh(now);
        false
    }

    fn reload_config(&mut self) {
        let stamp = store::config_modified();
        if stamp == self.cfg_stamp {
            return;
        }
        self.cfg_stamp = stamp;
        let (cfg, error) = store::load_config();
        match &error {
            Some(e) => store::log(&format!("config error, defaults in use: {e}")),
            None => store::log("config reloaded"),
        }
        self.sched.rules = cfg.rules();
        self.badge.set_corner(&cfg.badge_corner);
        if cfg.calendar_ics_url != self.cfg.calendar_ics_url || cfg.calendar_all_events != self.cfg.calendar_all_events {
            self.cal = Feed::start(&cfg.calendar_ics_url, cfg.calendar_all_events);
        }
        self.cfg = cfg;
        self.cfg_error = error;
    }

    fn save_state(&mut self) {
        self.state.day = self.sched.day();
        self.state.exits_used = self.sched.exits_used();
        self.state.day_screen_secs = self.sched.day_screen_secs;
        self.state.since_long_secs = self.sched.since_long_secs;
        store::save_state(&self.state);
    }

    fn shutdown(&mut self) {
        self.save_state();
        cover::hide();
        self.badge.hide();
        self.tray.remove();
        store::log("stop");
    }
}

// ------------------------------------------------------ window plumbing ----

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` on the app unless it is already in use further up the stack
/// (a modal menu or a shell call can re-enter the window procedure).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

fn on_menu(hwnd: HWND) {
    let Some((paused, pauses)) =
        with_app(|a| (matches!(a.sched.phase, Phase::Paused { .. }), a.cfg.pause_choices()))
    else {
        return;
    };
    // The menu runs its own message loop, so the app must not be borrowed here.
    let cmd = tray::popup(hwnd, paused, &pauses, tray::autostart_enabled());
    if cmd != 0 && with_app(|a| a.command(cmd)) == Some(true) {
        unsafe { DestroyWindow(hwnd) };
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            let quit = with_app(|a| {
                a.tick();
                a.quit
            });
            if quit == Some(true) {
                DestroyWindow(hwnd);
            }
            0
        }
        tray::WM_TRAY => {
            match lp as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => on_menu(hwnd),
                WM_LBUTTONUP => {
                    with_app(|a| a.show_status());
                }
                _ => {}
            }
            0
        }
        badge::WM_BADGE_BUTTON => {
            with_app(|a| a.snooze());
            0
        }
        cover::WM_COVER_EXIT => {
            with_app(|a| a.emergency_exit());
            0
        }
        cover::WM_COVER_START => {
            with_app(|a| a.start_cycle());
            0
        }
        cover::WM_COVER_ESC => {
            DestroyWindow(hwnd);
            0
        }
        WM_WTSSESSION_CHANGE => {
            match wp {
                WTS_SESSION_LOCK => {
                    with_app(|a| a.locked = true);
                }
                WTS_SESSION_UNLOCK => {
                    with_app(|a| a.locked = false);
                }
                _ => {}
            }
            0
        }
        WM_DISPLAYCHANGE => {
            cover::rebuild();
            with_app(|a| a.badge.place());
            0
        }
        WM_DESTROY => {
            with_app(|a| a.shutdown());
            PostQuitMessage(0);
            0
        }
        m if m != 0 && m == TASKBAR_CREATED.with(|c| c.get()) => {
            with_app(|a| a.tray.add());
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn run(demo: bool) {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // One instance only. The demo has its own name so it can run beside the real one.
        let name = wide(if demo { "Local\\ScreenBlockerDemo" } else { "Local\\ScreenBlocker" });
        let mutex = CreateMutexW(null(), 0, name.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        store::set_demo(demo);
        std::panic::set_hook(Box::new(|info| store::log(&format!("panic: {info}"))));

        let instance = GetModuleHandleW(null());
        let class = wide("ScreenBlockerMain");
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(main_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        RegisterClassExW(&wc);
        // A normal top-level window that is never shown: it must receive
        // broadcasts (taskbar restart, display change), which message-only windows do not.
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_OVERLAPPED, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() {
            store::log("could not create the main window");
            return;
        }
        WTSRegisterSessionNotification(hwnd, 0);
        let taskbar = wide("TaskbarCreated");
        TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(taskbar.as_ptr())));

        let app = App::new(hwnd, demo);
        APP.with(|cell| *cell.borrow_mut() = Some(app));
        with_app(|a| a.start());
        SetTimer(hwnd, TIMER_ID, 1000, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|cell| cell.borrow_mut().take());
    }
}

// ------------------------------------------------------------- preview ----

/// Renders every screen element to PNG with the same code that paints the
/// live windows.
fn preview(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;

    let badges = [
        ("badge-5min.png", minutes_badge("Break in", 5, Some(String::from("+5 min")))),
        ("badge-3min.png", minutes_badge("Break in", 3, Some(String::from("+5 min")))),
        ("badge-countdown.png", countdown_badge("Break in", 42, None)),
        ("badge-last-seconds.png", countdown_badge("Break in", 7, None)),
        ("badge-after-call.png", countdown_badge("Call over. Break in", 55, Some(String::from("+5 min")))),
        ("badge-before-call.png", countdown_badge("Call at 14:00. Break in", 38, None)),
    ];
    for (name, view) in badges {
        let canvas = Canvas::new(paint::BADGE_W * 2, paint::BADGE_H * 2);
        paint::draw_badge(canvas.dc, canvas.w, canvas.h, &view);
        canvas.save_png(&dir.join(name))?;
    }

    let normal = BreakFacts { left: 581, total: 600, back_at: "14:32", on_task: 3000, long_every: None, load: None };
    for (i, card) in science::CARDS.iter().enumerate() {
        let view = cover_view(&normal, card, exit_line("K7Q2MX", 2));
        let canvas = Canvas::new(1920, 1080);
        paint::draw_cover(canvas.dc, canvas.w, canvas.h, &view, true);
        canvas.save_png(&dir.join(format!("cover-card-{:02}.png", i + 1)))?;
    }
    // A long break late in the day, on a small screen, with no exits left.
    let late = BreakFacts { left: 1437, total: 1500, back_at: "17:05", on_task: 3000, long_every: Some(150), load: Some((5.2, 4.5)) };
    let view = cover_view(&late, science::card(5), exit_line("", 0));
    let canvas = Canvas::new(1366, 768);
    paint::draw_cover(canvas.dc, canvas.w, canvas.h, &view, true);
    canvas.save_png(&dir.join("cover-long-break-late-day.png"))?;

    let view = cover_view(&normal, science::card(0), String::new());
    let canvas = Canvas::new(1280, 720);
    paint::draw_cover(canvas.dc, canvas.w, canvas.h, &view, false);
    canvas.save_png(&dir.join("cover-second-monitor.png"))?;

    // The break has run its length and the cover waits for Start.
    let view = ready_view(40 * 60, science::card(0));
    let canvas = Canvas::new(1920, 1080);
    paint::draw_cover(canvas.dc, canvas.w, canvas.h, &view, true);
    canvas.save_png(&dir.join("cover-ready.png"))?;

    let icons = [
        (16, "37", GREEN),
        (16, "5", AMBER),
        (16, "1", RED),
        (16, "C", BLUE),
        (16, "|", GREY),
        (16, "-", GREY),
        (24, "37", GREEN),
        (32, "37", GREEN),
    ];
    paint::icon_sheet(&icons, 8).save_png(&dir.join("tray-icons.png"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--preview") {
        let dir = args.get(i + 1).cloned().unwrap_or_else(|| String::from("preview"));
        let code = match preview(Path::new(&dir)) {
            Ok(()) => 0,
            Err(e) => {
                store::log(&format!("preview failed: {e}"));
                1
            }
        };
        std::process::exit(code);
    }
    // Writes the commented config.toml beside the exe, if it is not there yet.
    if args.iter().any(|a| a == "--init") {
        let (_, error) = store::load_config();
        std::process::exit(if error.is_none() && store::config_path().exists() { 0 } else { 1 });
    }
    run(args.iter().any(|a| a == "--demo"));
}
