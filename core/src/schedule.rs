//! Break scheduler. Pure logic: no Windows calls, driven once a second by `tick`.
//! Every rule in here is exercised by the tests at the bottom of the file.

/// A tick that arrives this late means the machine slept or the process stalled.
const GAP_SECS: u64 = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// Screen time that makes a break due.
    pub work_secs: u32,
    /// One second of rest is earned per this many seconds of screen time.
    pub rest_ratio: u32,
    pub rest_min_secs: u32,
    pub rest_max_secs: u32,
    /// Seconds before the break at which a badge appears, e.g. 300, 180, 60.
    pub warn_at_secs: Vec<u32>,
    /// Length of the final seconds countdown.
    pub countdown_secs: u32,
    pub snooze_secs: u32,
    pub snoozes_per_break: u32,
    /// No input for this long, with no call and no video, means "away".
    pub away_after_secs: u32,
    pub exits_per_day: u32,
    pub count_video: bool,
    /// What a badge calls "1 min". 60 in real use; shorter in the demo.
    pub unit_secs: u32,
    /// A call must be over for this long before the break starts.
    pub call_grace_secs: u32,
    /// Warning length when a break follows a call or is squeezed in before one.
    pub short_notice_secs: u32,
    /// After an emergency exit the break comes back this much later.
    pub exit_requeue_secs: u32,
    /// A break must end this long before a calendar event starts.
    pub event_margin_secs: u32,
    /// The cover lifts this long before a calendar event starts.
    pub event_release_secs: u32,
    /// A calendar event with no live call this long after its start was skipped.
    pub event_noshow_secs: u32,
    /// Below this much screen time a break is not pulled forward for an event.
    pub early_min_screen_secs: u32,
    /// After this much screen time without a long rest, the next break is
    /// long. 0 switches long breaks off.
    pub long_every_secs: u32,
    pub long_rest_secs: u32,
    /// A break that has run its length keeps the cover up until the user
    /// starts the next cycle. Off: the cover lifts and counting starts by itself.
    pub wait_for_start: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            work_secs: 40 * 60,
            rest_ratio: 5,
            rest_min_secs: 5 * 60,
            rest_max_secs: 20 * 60,
            warn_at_secs: vec![300, 180, 60],
            countdown_secs: 60,
            snooze_secs: 300,
            snoozes_per_break: 1,
            away_after_secs: 300,
            exits_per_day: 2,
            count_video: true,
            unit_secs: 60,
            call_grace_secs: 20,
            short_notice_secs: 60,
            exit_requeue_secs: 600,
            event_margin_secs: 120,
            event_release_secs: 60,
            event_noshow_secs: 300,
            early_min_screen_secs: 20 * 60,
            long_every_secs: 150 * 60,
            long_rest_secs: 25 * 60,
            wait_for_start: true,
        }
    }
}

/// What the world looks like this second.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// Unix seconds.
    pub now: u64,
    /// Local day number; the emergency-exit budget and daily load reset when it changes.
    pub day: u32,
    pub idle_secs: u32,
    pub locked: bool,
    pub in_call: bool,
    pub presenting: bool,
    pub video: bool,
    /// Next or ongoing calendar call: start, end (unix seconds).
    pub event: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Call,
    Presenting,
    Calendar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Emergency,
    ForEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Working,
    /// `cap` limits the coming break so it ends before a calendar event.
    Warning { deadline: u64, cap: Option<u32> },
    Break { until: u64, total: u32 },
    /// The break has run its length and the cover waits for `start`. Nothing
    /// is counted meanwhile. `since` is when the rest began.
    Ready { since: u64 },
    Held { why: Hold, free_since: Option<u64> },
    Paused { until: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// "Break in N min", shown briefly.
    Badge { units: u32 },
    /// Seconds countdown, shown until the break starts.
    Countdown { secs: u32 },
    BadgeHide,
    BreakStart { until: u64, total: u32 },
    /// The break has run its length; the cover stays until the user starts.
    Ready,
    BreakEnd(End),
    Hold(Hold),
    Release,
    /// Enough time away: the cycle starts over without a break.
    Reset,
    Snoozed { secs: u32 },
}

/// What the tray icon and tooltip should say.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Working { to_break: u32 },
    Away { to_break: u32 },
    Warning { left: u32 },
    Break { left: u32, total: u32 },
    Ready,
    Held(Hold),
    Paused { left: u32 },
}

pub struct Sched {
    pub rules: Rules,
    pub phase: Phase,
    /// Screen time in the current cycle.
    pub screen_secs: u32,
    /// Screen time since local midnight.
    pub day_screen_secs: u32,
    /// Screen time since the last long rest.
    pub since_long_secs: u32,
    away: bool,
    away_secs: u32,
    prev_engaged: bool,
    snoozes_used: u32,
    exits_used: u32,
    day: u32,
    fired: Vec<u32>,
    last_now: u64,
}

impl Sched {
    pub fn new(rules: Rules) -> Sched {
        Sched {
            rules,
            phase: Phase::Working,
            screen_secs: 0,
            day_screen_secs: 0,
            since_long_secs: 0,
            away: false,
            away_secs: 0,
            prev_engaged: false,
            snoozes_used: 0,
            exits_used: 0,
            day: 0,
            fired: Vec::new(),
            last_now: 0,
        }
    }

    /// Restores counters saved by an earlier run on the same day.
    pub fn restore_day(&mut self, day: u32, exits_used: u32, day_screen_secs: u32) {
        self.day = day;
        self.exits_used = exits_used;
        self.day_screen_secs = day_screen_secs;
    }

    pub fn day(&self) -> u32 {
        self.day
    }

    pub fn exits_used(&self) -> u32 {
        self.exits_used
    }

    pub fn exits_left(&self) -> u32 {
        self.rules.exits_per_day.saturating_sub(self.exits_used)
    }

    /// Longest warning the rules ask for.
    fn lead(&self) -> u32 {
        let longest = self.rules.warn_at_secs.iter().copied().max().unwrap_or(0);
        longest.max(self.rules.countdown_secs)
    }

    /// Rest earned by `screen` seconds of screen time.
    pub fn rest_for(&self, screen: u32) -> u32 {
        let r = &self.rules;
        let max = r.rest_max_secs.max(r.rest_min_secs);
        (screen / r.rest_ratio.max(1)).clamp(r.rest_min_secs, max)
    }

    /// True when the next break will be a long one.
    pub fn long_due(&self) -> bool {
        self.rules.long_every_secs > 0 && self.since_long_secs >= self.rules.long_every_secs
    }

    /// Length of the break that `screen` seconds would lead to right now.
    fn planned_rest(&self, screen: u32) -> u32 {
        let rest = self.rest_for(screen);
        if self.long_due() {
            rest.max(self.rules.long_rest_secs)
        } else {
            rest
        }
    }

    pub fn face(&self, now: u64) -> Face {
        let to_break = self.rules.work_secs.saturating_sub(self.screen_secs);
        match self.phase {
            Phase::Working if self.away => Face::Away { to_break },
            Phase::Working => Face::Working { to_break },
            Phase::Warning { deadline, .. } => Face::Warning { left: deadline.saturating_sub(now) as u32 },
            Phase::Break { until, total } => Face::Break { left: until.saturating_sub(now) as u32, total },
            Phase::Ready { .. } => Face::Ready,
            Phase::Held { why, .. } => Face::Held(why),
            Phase::Paused { until } => Face::Paused { left: until.saturating_sub(now) as u32 },
        }
    }

    pub fn tick(&mut self, inp: &Inputs) -> Vec<Event> {
        let mut out = Vec::new();
        let dt = if self.last_now == 0 { 0 } else { inp.now.saturating_sub(self.last_now) };
        self.last_now = inp.now;
        if inp.day != self.day {
            self.day = inp.day;
            self.exits_used = 0;
            self.day_screen_secs = 0;
        }
        let gap = dt > GAP_SECS;
        let dt = dt.min(u32::MAX as u64) as u32;

        let credited = if matches!(self.phase, Phase::Break { .. } | Phase::Ready { .. }) {
            false
        } else {
            self.account(inp, dt, gap, &mut out)
        };

        match self.phase.clone() {
            Phase::Working => self.on_working(inp, &mut out),
            Phase::Warning { deadline, cap } => self.on_warning(inp, deadline, cap, credited, &mut out),
            Phase::Break { until, total } => self.on_break(inp, until, total, &mut out),
            Phase::Ready { .. } => {
                // The rule was switched off while the cover was waiting.
                if !self.rules.wait_for_start {
                    out.extend(self.start(inp.now));
                }
            }
            Phase::Held { why, free_since } => self.on_held(inp, why, free_since, credited, &mut out),
            Phase::Paused { until } => {
                if inp.now >= until {
                    self.phase = Phase::Working;
                }
            }
        }
        out
    }

    /// Books this second as screen time or as time away. Returns true when
    /// time away has just paid back screen time.
    fn account(&mut self, inp: &Inputs, dt: u32, gap: bool, out: &mut Vec<Event>) -> bool {
        let engaged = inp.in_call || inp.presenting || (inp.video && self.rules.count_video);
        let idle_away = inp.idle_secs >= self.rules.away_after_secs && !engaged;
        let away_now = gap || inp.locked || idle_away;
        let was_engaged = self.prev_engaged;
        self.prev_engaged = engaged;

        if away_now {
            if self.away {
                self.away_secs = self.away_secs.saturating_add(dt);
            } else {
                self.away = true;
                if gap {
                    self.away_secs = dt;
                } else if inp.locked || was_engaged {
                    self.away_secs = 0;
                } else {
                    // The idle stretch was booked as screen time until now. Take it back.
                    let back = inp.idle_secs.min(self.screen_secs);
                    self.screen_secs -= back;
                    self.day_screen_secs = self.day_screen_secs.saturating_sub(back);
                    self.since_long_secs = self.since_long_secs.saturating_sub(back);
                    self.away_secs = inp.idle_secs;
                }
            }
            return false;
        }

        let mut credited = false;
        if self.away {
            self.away = false;
            if self.away_secs >= self.rules.away_after_secs {
                let before = self.screen_secs;
                let credit = self.away_secs.saturating_mul(self.rules.rest_ratio);
                self.screen_secs = before.saturating_sub(credit);
                credited = true;
                if before > 0 && self.screen_secs == 0 {
                    out.push(Event::Reset);
                }
            }
            // Away for as long as a long break: that was the long break.
            if self.rules.long_every_secs > 0 && self.away_secs >= self.rules.long_rest_secs {
                self.since_long_secs = 0;
            }
            self.away_secs = 0;
        }
        self.screen_secs = self.screen_secs.saturating_add(dt);
        self.day_screen_secs = self.day_screen_secs.saturating_add(dt);
        self.since_long_secs = self.since_long_secs.saturating_add(dt);
        credited
    }

    /// A calendar event that still matters: upcoming, or running and recent
    /// enough that the user may still join it.
    fn live_event(&self, inp: &Inputs) -> Option<(u64, u64)> {
        let noshow = self.rules.event_noshow_secs as u64;
        inp.event.filter(|&(s, e)| e > inp.now && (s > inp.now || inp.now < s + noshow))
    }

    fn on_working(&mut self, inp: &Inputs, out: &mut Vec<Event>) {
        if self.away {
            return;
        }
        let now = inp.now;
        let lead = self.lead() as u64;
        let notice = self.rules.short_notice_secs as u64;
        let margin = self.rules.event_margin_secs as u64;
        let rest_min = self.rules.rest_min_secs as u64;
        let work = self.rules.work_secs as u64;
        let screen = self.screen_secs as u64;

        let live = self.live_event(inp);
        let ongoing = matches!(live, Some((s, _)) if s <= now);
        let upcoming = live.and_then(|(s, _)| (s > now).then_some(s));
        let due = screen + lead >= work;

        if due {
            if inp.in_call {
                self.hold(Hold::Call, out);
            } else if inp.presenting {
                self.hold(Hold::Presenting, out);
            } else if ongoing {
                self.hold(Hold::Calendar, out);
            } else if let Some(s) = upcoming {
                let rest = self.planned_rest(self.screen_secs.max(self.rules.work_secs)) as u64;
                if s >= now + lead + rest + margin {
                    self.start_warning(now, lead as u32, None, out);
                } else if now + notice + rest_min + margin <= s {
                    let cap = (s - margin - now - notice) as u32;
                    self.start_warning(now, notice as u32, Some(cap), out);
                } else {
                    self.hold(Hold::Calendar, out);
                }
            } else {
                self.start_warning(now, lead as u32, None, out);
            }
            return;
        }

        // Not due yet. If the normal break would run into a scheduled call,
        // take a shorter one now, at the last moment it still fits.
        let Some(s) = upcoming else { return };
        if inp.in_call || inp.presenting || self.screen_secs < self.rules.early_min_screen_secs {
            return;
        }
        let to_due = work.saturating_sub(screen + lead);
        let normal_end = now + to_due + lead + self.planned_rest(self.rules.work_secs) as u64 + margin;
        if s >= normal_end {
            return;
        }
        let rest_now = self.rest_for(self.screen_secs) as u64;
        let tight = now + notice + rest_now + margin >= s;
        let fits = now + notice + rest_min + margin <= s;
        if tight && fits {
            let cap = (s - margin - now - notice) as u32;
            self.start_warning(now, notice as u32, Some(cap), out);
        }
    }

    fn on_warning(&mut self, inp: &Inputs, deadline: u64, cap: Option<u32>, credited: bool, out: &mut Vec<Event>) {
        let now = inp.now;
        if inp.in_call {
            out.push(Event::BadgeHide);
            return self.hold(Hold::Call, out);
        }
        if inp.presenting {
            out.push(Event::BadgeHide);
            return self.hold(Hold::Presenting, out);
        }
        let live = self.live_event(inp);
        if matches!(live, Some((s, _)) if s <= now) {
            out.push(Event::BadgeHide);
            return self.hold(Hold::Calendar, out);
        }
        // Time away paid back enough that no break is due any more.
        let work = self.rules.work_secs as u64;
        if credited && cap.is_none() && (self.screen_secs as u64 + self.lead() as u64) < work {
            out.push(Event::BadgeHide);
            self.phase = Phase::Working;
            return;
        }
        // A calendar event that appeared late: shrink the break or wait.
        let mut cap = cap;
        if let Some((s, _)) = live {
            let room = s.saturating_sub(self.rules.event_margin_secs as u64).saturating_sub(deadline);
            if room < self.rules.rest_min_secs as u64 {
                out.push(Event::BadgeHide);
                return self.hold(Hold::Calendar, out);
            }
            let want = cap.unwrap_or_else(|| self.planned_rest(self.screen_secs)) as u64;
            if room < want {
                cap = Some(room as u32);
            }
        }

        let left = deadline.saturating_sub(now) as u32;
        if left == 0 {
            let mut rest = self.planned_rest(self.screen_secs);
            if let Some(c) = cap {
                rest = rest.min(c).max(1);
            }
            let until = now + rest as u64;
            self.phase = Phase::Break { until, total: rest };
            out.push(Event::BadgeHide);
            out.push(Event::BreakStart { until, total: rest });
        } else {
            self.phase = Phase::Warning { deadline, cap };
            self.emit_warning(left, out);
        }
    }

    fn on_break(&mut self, inp: &Inputs, until: u64, total: u32, out: &mut Vec<Event>) {
        let now = inp.now;
        if now >= until {
            if self.rules.long_every_secs > 0 && total >= self.rules.long_rest_secs {
                self.since_long_secs = 0;
            }
            self.finish_cycle();
            if self.rules.wait_for_start {
                self.phase = Phase::Ready { since: until.saturating_sub(total as u64) };
                out.push(Event::Ready);
            } else {
                out.push(Event::BreakEnd(End::Done));
            }
            return;
        }
        // A scheduled call is about to start: lift the cover, owe the rest.
        if let Some((s, e)) = inp.event {
            let release = self.rules.event_release_secs as u64;
            let noshow = self.rules.event_noshow_secs as u64;
            if e > now && s <= now + release && now < s + noshow {
                let taken = total.saturating_sub((until - now) as u32);
                self.pay_back(taken);
                self.phase = Phase::Held { why: Hold::Calendar, free_since: None };
                out.push(Event::BreakEnd(End::ForEvent));
                out.push(Event::Hold(Hold::Calendar));
            }
        }
    }

    fn on_held(&mut self, inp: &Inputs, why: Hold, free_since: Option<u64>, credited: bool, out: &mut Vec<Event>) {
        let now = inp.now;
        let work = self.rules.work_secs as u64;
        if credited && (self.screen_secs as u64 + self.lead() as u64) < work {
            self.phase = Phase::Working;
            out.push(Event::Release);
            return;
        }
        let notice = self.rules.short_notice_secs as u64;
        let margin = self.rules.event_margin_secs as u64;
        let rest_min = self.rules.rest_min_secs as u64;
        let live = self.live_event(inp);

        let blocker = if inp.in_call {
            Some(Hold::Call)
        } else if inp.presenting {
            Some(Hold::Presenting)
        } else {
            match live {
                Some((s, _)) if s <= now || now + notice + rest_min + margin > s => Some(Hold::Calendar),
                _ => None,
            }
        };

        match blocker {
            Some(b) => {
                if b != why {
                    out.push(Event::Hold(b));
                }
                self.phase = Phase::Held { why: b, free_since: None };
            }
            None => {
                let since = free_since.unwrap_or(now);
                if !self.away && now.saturating_sub(since) >= self.rules.call_grace_secs as u64 {
                    let cap = live.map(|(s, _)| (s - margin - now - notice) as u32);
                    out.push(Event::Release);
                    self.start_warning(now, notice as u32, cap, out);
                } else {
                    self.phase = Phase::Held { why, free_since: Some(since) };
                }
            }
        }
    }

    fn hold(&mut self, why: Hold, out: &mut Vec<Event>) {
        self.phase = Phase::Held { why, free_since: None };
        out.push(Event::Hold(why));
    }

    fn start_warning(&mut self, now: u64, lead: u32, cap: Option<u32>, out: &mut Vec<Event>) {
        self.fired = self.rules.warn_at_secs.iter().copied().filter(|&m| m > lead).collect();
        self.phase = Phase::Warning { deadline: now + lead as u64, cap };
        self.emit_warning(lead, out);
    }

    fn emit_warning(&mut self, left: u32, out: &mut Vec<Event>) {
        let countdown = self.rules.countdown_secs;
        if left <= countdown {
            out.push(Event::Countdown { secs: left });
            return;
        }
        // Several marks can be crossed at once after a snooze; show the nearest.
        let mut crossed: Option<u32> = None;
        for &m in &self.rules.warn_at_secs {
            if m > countdown && left <= m && !self.fired.contains(&m) {
                crossed = Some(crossed.map_or(m, |c| c.min(m)));
            }
        }
        if let Some(m) = crossed {
            for &k in &self.rules.warn_at_secs {
                if k >= m && !self.fired.contains(&k) {
                    self.fired.push(k);
                }
            }
            out.push(Event::Badge { units: m.div_ceil(self.rules.unit_secs.max(1)) });
        }
    }

    fn finish_cycle(&mut self) {
        self.screen_secs = 0;
        self.snoozes_used = 0;
        self.away = false;
        self.away_secs = 0;
        self.fired.clear();
        self.phase = Phase::Working;
    }

    /// Rest already taken buys back screen time at the same ratio.
    fn pay_back(&mut self, rested: u32) {
        let credit = rested.saturating_mul(self.rules.rest_ratio);
        self.screen_secs = self.screen_secs.saturating_sub(credit);
    }

    pub fn can_snooze(&self, now: u64, event: Option<(u64, u64)>) -> bool {
        let Phase::Warning { deadline, cap: None } = self.phase else { return false };
        if self.snoozes_used >= self.rules.snoozes_per_break {
            return false;
        }
        // The moved break must still end before a scheduled call.
        match event.filter(|&(s, _)| s > now) {
            Some((s, _)) => {
                let rest = self.planned_rest(self.screen_secs) as u64;
                deadline + self.rules.snooze_secs as u64 + rest + self.rules.event_margin_secs as u64 <= s
            }
            None => true,
        }
    }

    pub fn snooze(&mut self, now: u64, event: Option<(u64, u64)>) -> Vec<Event> {
        let mut out = Vec::new();
        if !self.can_snooze(now, event) {
            return out;
        }
        if let Phase::Warning { deadline, cap } = self.phase.clone() {
            let deadline = deadline + self.rules.snooze_secs as u64;
            let left = deadline.saturating_sub(now) as u32;
            self.snoozes_used += 1;
            self.fired = self.rules.warn_at_secs.iter().copied().filter(|&m| m >= left).collect();
            self.phase = Phase::Warning { deadline, cap };
            out.push(Event::Snoozed { secs: left });
        }
        out
    }

    /// Ends a running break early. The break returns `exit_requeue_secs` later.
    pub fn emergency_exit(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        if !matches!(self.phase, Phase::Break { .. }) || self.exits_left() == 0 {
            return out;
        }
        self.exits_used += 1;
        self.screen_secs = self.rules.work_secs.saturating_sub(self.rules.exit_requeue_secs);
        self.snoozes_used = self.rules.snoozes_per_break;
        self.away = false;
        self.away_secs = 0;
        self.fired.clear();
        self.phase = Phase::Working;
        out.push(Event::BreakEnd(End::Emergency));
        out
    }

    /// The user is back at the screen after a finished break: the cover lifts
    /// and screen time counts from this second.
    pub fn start(&mut self, now: u64) -> Vec<Event> {
        let Phase::Ready { since } = self.phase else { return Vec::new() };
        // Rested for as long as a long break: that was the long break.
        if self.rules.long_every_secs > 0 && now.saturating_sub(since) >= self.rules.long_rest_secs as u64 {
            self.since_long_secs = 0;
        }
        self.finish_cycle();
        vec![Event::BreakEnd(End::Done)]
    }

    /// Menu command: a break after a five-second countdown.
    pub fn break_now(&mut self, now: u64) -> Vec<Event> {
        let mut out = Vec::new();
        if matches!(self.phase, Phase::Break { .. } | Phase::Ready { .. }) {
            return out;
        }
        out.push(Event::BadgeHide);
        let lead = self.rules.countdown_secs.clamp(1, 5);
        self.start_warning(now, lead, None, &mut out);
        out
    }

    pub fn pause(&mut self, until: u64) -> Vec<Event> {
        if matches!(self.phase, Phase::Break { .. } | Phase::Ready { .. }) {
            return Vec::new();
        }
        self.phase = Phase::Paused { until };
        vec![Event::BadgeHide]
    }

    pub fn resume(&mut self) {
        if matches!(self.phase, Phase::Paused { .. }) {
            self.phase = Phase::Working;
        }
    }

    /// Picks a break back up after the process was restarted in the middle of it.
    pub fn resume_break(&mut self, until: u64, now: u64) -> Vec<Event> {
        if until <= now {
            return Vec::new();
        }
        let total = (until - now).min(u32::MAX as u64) as u32;
        self.phase = Phase::Break { until, total };
        vec![Event::BreakStart { until, total }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000;

    struct Sim {
        s: Sched,
        inp: Inputs,
        log: Vec<(u64, Event)>,
    }

    /// The shipped rules with a 50-minute block. The arithmetic in these tests
    /// is written for 3000 s; the shipped 40 minutes has its own test.
    fn fifty() -> Rules {
        Rules { work_secs: 50 * 60, ..Rules::default() }
    }

    /// The same, except that a finished break starts the next cycle by
    /// itself. Most tests run whole cycles with nobody there to click.
    fn auto() -> Rules {
        Rules { wait_for_start: false, ..fifty() }
    }

    impl Sim {
        fn new() -> Sim {
            Sim::with(auto())
        }

        fn with(rules: Rules) -> Sim {
            let mut sim = Sim {
                s: Sched::new(rules),
                inp: Inputs { now: T0, day: 1, ..Inputs::default() },
                log: Vec::new(),
            };
            sim.step();
            sim
        }

        fn step(&mut self) {
            let events = self.s.tick(&self.inp);
            for e in events {
                self.log.push((self.inp.now, e));
            }
        }

        /// The user is at the keyboard for `secs` seconds.
        fn work(&mut self, secs: u32) {
            for _ in 0..secs {
                self.inp.now += 1;
                self.inp.idle_secs = 0;
                self.step();
            }
        }

        /// Nobody touches the machine for `secs` seconds.
        fn idle(&mut self, secs: u32) {
            for _ in 0..secs {
                self.inp.now += 1;
                self.inp.idle_secs += 1;
                self.step();
            }
        }

        fn take(&mut self, events: Vec<Event>) {
            for e in events {
                self.log.push((self.inp.now, e));
            }
        }

        fn events(&self) -> Vec<Event> {
            self.log.iter().map(|(_, e)| e.clone()).collect()
        }

        fn time_of(&self, wanted: &Event) -> u64 {
            self.log.iter().find(|(_, e)| e == wanted).map(|(t, _)| *t).expect("event not seen")
        }

        fn break_start(&self) -> (u64, u64, u32) {
            self.log
                .iter()
                .rev()
                .find_map(|(t, e)| match e {
                    Event::BreakStart { until, total } => Some((*t, *until, *total)),
                    _ => None,
                })
                .expect("no break started")
        }

        fn has_badges(&self) -> bool {
            self.events().iter().any(|e| matches!(e, Event::Badge { .. }))
        }
    }

    #[test]
    fn warns_at_five_three_one_then_counts_seconds() {
        let mut sim = Sim::new();
        sim.work(3000);
        let five = sim.time_of(&Event::Badge { units: 5 });
        let three = sim.time_of(&Event::Badge { units: 3 });
        let first_second = sim.time_of(&Event::Countdown { secs: 60 });
        let last_second = sim.time_of(&Event::Countdown { secs: 1 });
        let (started, until, total) = sim.break_start();
        assert_eq!(five, T0 + 2700);
        assert_eq!(three - five, 120);
        assert_eq!(first_second - five, 240);
        assert_eq!(last_second - five, 299);
        assert_eq!(started - five, 300);
        assert_eq!(total, 600);
        assert_eq!(until, started + 600);
        // No "1 min" badge: the seconds countdown replaces it.
        assert!(!sim.events().contains(&Event::Badge { units: 1 }));
    }

    #[test]
    fn the_shipped_block_is_forty_minutes_and_earns_eight_of_rest() {
        let mut sim = Sim::with(Rules::default());
        sim.work(2400);
        let (started, until, total) = sim.break_start();
        assert_eq!(sim.time_of(&Event::Badge { units: 5 }), T0 + 2100);
        assert_eq!(started, T0 + 2400);
        assert_eq!(total, 480);
        assert_eq!(until, started + 480);
    }

    #[test]
    fn break_ends_on_time_and_restarts_the_cycle() {
        let mut sim = Sim::new();
        sim.work(3000);
        let (started, until, _) = sim.break_start();
        sim.idle(600);
        assert_eq!(sim.time_of(&Event::BreakEnd(End::Done)), until);
        assert_eq!(until - started, 600);
        assert_eq!(sim.s.phase, Phase::Working);
        assert_eq!(sim.s.screen_secs, 0);
    }

    #[test]
    fn rest_is_screen_time_over_ratio_within_bounds() {
        let s = Sched::new(Rules::default());
        assert_eq!(s.rest_for(600), 300);
        assert_eq!(s.rest_for(3000), 600);
        assert_eq!(s.rest_for(5400), 1080);
        assert_eq!(s.rest_for(9000), 1200);
    }

    #[test]
    fn time_away_pays_back_one_to_five() {
        let mut sim = Sim::new();
        sim.work(2100);
        sim.idle(360);
        sim.work(1);
        // 2100 s of work, 360 s away, 1800 s paid back.
        assert!((295..=305).contains(&sim.s.screen_secs), "screen = {}", sim.s.screen_secs);
        assert!(!sim.events().contains(&Event::Reset));
    }

    #[test]
    fn a_short_lock_is_not_rest() {
        let mut sim = Sim::new();
        sim.work(1800);
        sim.inp.locked = true;
        sim.idle(120);
        sim.inp.locked = false;
        sim.work(1);
        assert!((1800..=1802).contains(&sim.s.screen_secs), "screen = {}", sim.s.screen_secs);
    }

    #[test]
    fn a_long_absence_resets_the_cycle_without_a_break() {
        let mut sim = Sim::new();
        sim.work(2400);
        sim.inp.locked = true;
        sim.idle(600);
        sim.inp.locked = false;
        sim.work(1);
        assert!(sim.events().contains(&Event::Reset));
        assert!(sim.s.screen_secs <= 1);
        assert!(!sim.has_badges());
    }

    #[test]
    fn sleep_counts_as_time_away() {
        let mut sim = Sim::new();
        sim.work(2400);
        sim.inp.now += 3600;
        sim.step();
        sim.work(1);
        assert!(sim.events().contains(&Event::Reset));
    }

    #[test]
    fn video_without_input_is_still_screen_time() {
        let mut sim = Sim::new();
        sim.work(600);
        sim.inp.video = true;
        sim.idle(900);
        assert_eq!(sim.s.screen_secs, 1500);

        let mut sim = Sim::with(Rules { count_video: false, ..Rules::default() });
        sim.work(600);
        sim.inp.video = true;
        sim.idle(900);
        // The idle stretch is not booked: screen time stays at the 600 s worked.
        assert!((598..=600).contains(&sim.s.screen_secs), "screen = {}", sim.s.screen_secs);
    }

    #[test]
    fn a_live_call_holds_the_break_until_it_ends() {
        let mut sim = Sim::new();
        sim.work(2600);
        sim.inp.in_call = true;
        sim.work(1900);
        assert!(sim.events().contains(&Event::Hold(Hold::Call)));
        assert!(!sim.has_badges());
        let call_end = sim.inp.now;
        sim.inp.in_call = false;
        sim.work(200);
        let released = sim.time_of(&Event::Release);
        let (started, _, total) = sim.break_start();
        assert_eq!(released - call_end, 21);
        assert_eq!(started - released, 60);
        // About 4580 s of screen time earns about 916 s of rest.
        assert!((900..=930).contains(&total), "total = {total}");
        assert!(!sim.has_badges());
    }

    #[test]
    fn a_call_that_starts_during_the_warning_cancels_it() {
        let mut sim = Sim::new();
        sim.work(2800);
        sim.log.clear();
        sim.inp.in_call = true;
        sim.work(1);
        assert_eq!(sim.events(), vec![Event::BadgeHide, Event::Hold(Hold::Call)]);
    }

    #[test]
    fn break_is_pulled_forward_before_a_scheduled_call() {
        let mut sim = Sim::new();
        sim.work(1800);
        let start = sim.inp.now + 1200;
        sim.inp.event = Some((start, start + 1800));
        sim.work(700);
        let (started, until, total) = sim.break_start();
        assert!(!sim.has_badges());
        assert!(total >= 300, "total = {total}");
        assert!(until <= start - 120, "break ends {} s before the call", start - until);
        assert!(start - until <= 125, "break ends {} s before the call", start - until);
        assert!(started < start - 400);
    }

    #[test]
    fn with_no_room_before_a_call_the_break_waits_until_after() {
        let mut sim = Sim::new();
        sim.work(2690);
        let start = sim.inp.now + 240;
        sim.inp.event = Some((start, start + 1800));
        sim.work(240);
        assert!(sim.events().contains(&Event::Hold(Hold::Calendar)));
        sim.inp.in_call = true;
        sim.work(1800);
        sim.inp.in_call = false;
        sim.work(100);
        let order: Vec<Event> = sim
            .events()
            .into_iter()
            .filter(|e| matches!(e, Event::Hold(_) | Event::Release | Event::BreakStart { .. }))
            .collect();
        assert_eq!(order[0], Event::Hold(Hold::Calendar));
        assert_eq!(order[1], Event::Hold(Hold::Call));
        assert_eq!(order[2], Event::Release);
        assert!(matches!(order[3], Event::BreakStart { .. }));
        assert!(!sim.has_badges());
    }

    #[test]
    fn a_skipped_meeting_does_not_hold_the_break_for_long() {
        let mut sim = Sim::new();
        sim.work(2690);
        let start = sim.inp.now;
        sim.inp.event = Some((start, start + 3600));
        sim.work(500);
        assert!(sim.events().contains(&Event::Hold(Hold::Calendar)));
        let (started, _, _) = sim.break_start();
        // 300 s no-show window, 20 s grace, 60 s countdown.
        assert!((378..=384).contains(&(started - start)), "break started {} s in", started - start);
    }

    #[test]
    fn a_calendar_event_lifts_the_cover_and_keeps_the_rest_owed() {
        let mut sim = Sim::new();
        sim.work(3000);
        sim.idle(100);
        let start = sim.inp.now + 60;
        sim.inp.event = Some((start, start + 1800));
        sim.idle(1);
        assert!(sim.events().contains(&Event::BreakEnd(End::ForEvent)));
        assert!(matches!(sim.s.phase, Phase::Held { why: Hold::Calendar, .. }));
        // 101 s of rest taken buys back 505 s of the 3000.
        assert_eq!(sim.s.screen_secs, 2495);
    }

    #[test]
    fn only_one_snooze_per_break() {
        let mut sim = Sim::new();
        sim.work(2800);
        assert!(sim.s.can_snooze(sim.inp.now, None));
        let moved = sim.s.snooze(sim.inp.now, None);
        assert_eq!(moved, vec![Event::Snoozed { secs: 500 }]);
        assert!(!sim.s.can_snooze(sim.inp.now, None));
        assert!(sim.s.snooze(sim.inp.now, None).is_empty());
        sim.log.clear();
        sim.work(500);
        let five = sim.time_of(&Event::Badge { units: 5 });
        let three = sim.time_of(&Event::Badge { units: 3 });
        let (started, _, _) = sim.break_start();
        assert_eq!(three - five, 120);
        assert_eq!(started - five, 300);
    }

    #[test]
    fn snooze_never_pushes_a_break_into_a_call() {
        let mut sim = Sim::new();
        sim.work(2800);
        let start = sim.inp.now + 900;
        assert!(!sim.s.can_snooze(sim.inp.now, Some((start, start + 1800))));
    }

    #[test]
    fn emergency_exit_brings_the_break_back_and_is_budgeted() {
        let mut sim = Sim::new();
        sim.work(3000);
        sim.idle(30);
        let out = sim.s.emergency_exit();
        sim.take(out);
        assert!(sim.events().contains(&Event::BreakEnd(End::Emergency)));
        assert_eq!(sim.s.exits_left(), 1);
        assert_eq!(sim.s.screen_secs, 2400);

        let exit_at = sim.inp.now;
        sim.log.clear();
        sim.work(300);
        assert!(!sim.s.can_snooze(sim.inp.now, None));
        sim.work(300);
        let (started, _, total) = sim.break_start();
        assert_eq!(started - exit_at, 600);
        assert_eq!(total, 600);

        let out = sim.s.emergency_exit();
        sim.take(out);
        assert_eq!(sim.s.exits_left(), 0);
        sim.work(600);
        assert!(matches!(sim.s.phase, Phase::Break { .. }));
        assert!(sim.s.emergency_exit().is_empty());
        assert!(matches!(sim.s.phase, Phase::Break { .. }));

        sim.inp.day = 2;
        sim.idle(1);
        assert_eq!(sim.s.exits_left(), 2);
    }

    #[test]
    fn pause_suppresses_warnings_but_still_counts_screen_time() {
        let mut sim = Sim::new();
        sim.work(2000);
        let until = sim.inp.now + 1500;
        let out = sim.s.pause(until);
        sim.take(out);
        sim.log.clear();
        sim.work(1500);
        assert!(sim.events().is_empty(), "{:?}", sim.events());
        assert_eq!(sim.s.screen_secs, 3500);
        sim.work(1);
        assert!(sim.events().contains(&Event::Badge { units: 5 }));
    }

    #[test]
    fn break_now_counts_down_five_seconds_and_gives_the_minimum_rest() {
        let mut sim = Sim::new();
        sim.work(600);
        let out = sim.s.break_now(sim.inp.now);
        sim.take(out);
        sim.work(5);
        let (_, _, total) = sim.break_start();
        assert_eq!(total, 300);
        assert!(sim.events().contains(&Event::Countdown { secs: 5 }));
        assert!(sim.events().contains(&Event::Countdown { secs: 1 }));
    }

    #[test]
    fn a_break_survives_a_restart() {
        let mut s = Sched::new(auto());
        let events = s.resume_break(T0 + 200, T0);
        assert_eq!(events, vec![Event::BreakStart { until: T0 + 200, total: 200 }]);
        let mut inp = Inputs { now: T0, day: 1, ..Inputs::default() };
        s.tick(&inp);
        inp.now = T0 + 199;
        assert!(s.tick(&inp).is_empty());
        inp.now = T0 + 200;
        assert_eq!(s.tick(&inp), vec![Event::BreakEnd(End::Done)]);
    }

    /// One full cycle: work until the break starts, then sit it out.
    fn cycle(sim: &mut Sim) -> u32 {
        sim.work(3000);
        let (_, until, total) = sim.break_start();
        let wait = (until - sim.inp.now) as u32;
        sim.idle(wait);
        total
    }

    #[test]
    fn after_150_minutes_on_task_the_break_is_long() {
        let mut sim = Sim::new();
        assert_eq!(cycle(&mut sim), 600);
        assert_eq!(cycle(&mut sim), 600);
        assert!(!sim.s.long_due());
        sim.work(3000);
        let (_, until, total) = sim.break_start();
        assert_eq!(total, 1500);
        let wait = (until - sim.inp.now) as u32;
        sim.idle(wait);
        assert_eq!(sim.s.since_long_secs, 0);
        assert_eq!(cycle(&mut sim), 600);
    }

    #[test]
    fn a_long_absence_counts_as_the_long_break() {
        let mut sim = Sim::new();
        cycle(&mut sim);
        cycle(&mut sim);
        sim.inp.locked = true;
        sim.idle(1600);
        sim.inp.locked = false;
        sim.work(1);
        assert!(sim.s.since_long_secs <= 1);
        assert_eq!(cycle(&mut sim), 600);
    }

    #[test]
    fn long_breaks_can_be_switched_off() {
        let mut sim = Sim::with(Rules { long_every_secs: 0, ..auto() });
        for _ in 0..4 {
            assert_eq!(cycle(&mut sim), 600);
        }
    }

    #[test]
    fn a_call_can_shorten_a_long_break_which_then_stays_owed() {
        let mut sim = Sim::new();
        cycle(&mut sim);
        cycle(&mut sim);
        sim.work(2700);
        // The third break would be 25 min; a call starts 15 min after it begins.
        let start = sim.inp.now + 300 + 900;
        sim.inp.event = Some((start, start + 1800));
        sim.work(400);
        let (_, until, total) = sim.break_start();
        assert!(total < 1500, "total = {total}");
        assert!(until <= start - 120);
        assert!(sim.s.long_due());
    }

    #[test]
    fn a_finished_break_waits_for_the_user_and_counts_from_the_start() {
        let mut sim = Sim::with(fifty());
        sim.work(3000);
        let (_, until, _) = sim.break_start();
        sim.idle(600);
        assert_eq!(sim.time_of(&Event::Ready), until);
        assert!(!sim.events().contains(&Event::BreakEnd(End::Done)));
        assert_eq!(sim.s.face(sim.inp.now), Face::Ready);

        // Nothing counts and nothing else can begin while the cover waits.
        sim.work(900);
        assert!(matches!(sim.s.phase, Phase::Ready { .. }));
        assert_eq!(sim.s.screen_secs, 0);
        assert_eq!(sim.s.day_screen_secs, 3000);
        assert!(sim.s.pause(sim.inp.now + 600).is_empty());
        assert!(sim.s.break_now(sim.inp.now).is_empty());

        assert_eq!(sim.s.start(sim.inp.now), vec![Event::BreakEnd(End::Done)]);
        assert_eq!(sim.s.phase, Phase::Working);
        assert!(sim.s.start(sim.inp.now).is_empty());
        sim.work(100);
        assert_eq!(sim.s.screen_secs, 100);
        assert_eq!(sim.s.day_screen_secs, 3100);
    }

    #[test]
    fn a_long_wait_before_starting_counts_as_the_long_break() {
        let mut sim = Sim::with(fifty());
        sim.work(3000);
        // 600 s of break and 899 s of waiting: one second short of a long break.
        sim.idle(600 + 899);
        sim.s.start(sim.inp.now);
        assert_eq!(sim.s.since_long_secs, 3000);
        sim.work(3000);
        sim.idle(600 + 900);
        sim.s.start(sim.inp.now);
        assert_eq!(sim.s.since_long_secs, 0);
    }

    #[test]
    fn switching_the_wait_off_lets_a_waiting_cover_go() {
        let mut sim = Sim::with(fifty());
        sim.work(3000);
        sim.idle(600);
        assert!(matches!(sim.s.phase, Phase::Ready { .. }));
        sim.s.rules.wait_for_start = false;
        sim.idle(1);
        assert!(sim.events().contains(&Event::BreakEnd(End::Done)));
        assert_eq!(sim.s.phase, Phase::Working);
    }

    #[test]
    fn the_demo_rules_show_the_same_badges() {
        let mut sim = Sim::with(Rules {
            unit_secs: 4,
            work_secs: 26,
            warn_at_secs: vec![20, 12, 4],
            countdown_secs: 10,
            rest_min_secs: 10,
            rest_max_secs: 10,
            ..Rules::default()
        });
        sim.work(26);
        let five = sim.time_of(&Event::Badge { units: 5 });
        let three = sim.time_of(&Event::Badge { units: 3 });
        let ten = sim.time_of(&Event::Countdown { secs: 10 });
        let (started, _, total) = sim.break_start();
        assert_eq!(five, T0 + 6);
        assert_eq!(three, T0 + 14);
        assert_eq!(ten, T0 + 16);
        assert_eq!(started, T0 + 26);
        assert_eq!(total, 10);
    }
}
