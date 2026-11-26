use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBeep, NSBezelStyle, NSButton, NSCellImagePosition, NSColor, NSFont, NSFontWeightSemibold,
    NSImage, NSLineBreakMode, NSMenu, NSMenuItem, NSPanel, NSScreen, NSScreenSaverWindowLevel,
    NSStatusBar, NSStatusItem, NSStatusWindowLevel, NSTextAlignment, NSTextField,
    NSVariableStatusItemLength, NSView, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer, NSURL,
};

use crate::model::{Action, Model, Overlay, View};

pub fn run() {
    let demo = std::env::args().any(|arg| arg == "--demo");
    let Some(home) = std::env::var_os("HOME") else {
        eprintln!("Screen Blocker: HOME is unavailable.");
        return;
    };
    let app_dir = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(if demo {
            "Screen Blocker Demo"
        } else {
            "Screen Blocker"
        });
    let model = match Model::new(app_dir, demo) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("Screen Blocker could not open its settings: {error}");
            return;
        }
    };
    let mtm = MainThreadMarker::new().expect("AppKit must run on the main thread");
    autoreleasepool(|_| {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let controller = Controller::new(model, mtm);
        app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        app.run();
    });
}

#[derive(Default)]
struct SessionFlags {
    inactive: AtomicBool,
    screens_asleep: AtomicBool,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ScreenBlockerSessionObserver"]
    #[ivars = SessionFlags]
    struct SessionObserver;

    impl SessionObserver {
        #[unsafe(method(sessionResigned:))]
        fn session_resigned(&self, _: &NSNotification) {
            self.ivars().inactive.store(true, Ordering::Relaxed);
        }

        #[unsafe(method(sessionActivated:))]
        fn session_activated(&self, _: &NSNotification) {
            self.ivars().inactive.store(false, Ordering::Relaxed);
        }

        #[unsafe(method(screensSlept:))]
        fn screens_slept(&self, _: &NSNotification) {
            self.ivars().screens_asleep.store(true, Ordering::Relaxed);
        }

        #[unsafe(method(screensWoke:))]
        fn screens_woke(&self, _: &NSNotification) {
            self.ivars().screens_asleep.store(false, Ordering::Relaxed);
        }
    }
);

impl SessionObserver {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(SessionFlags::default());
        // Each selector only updates an atomic flag because notifications are
        // delivered on the thread that posts them.
        unsafe {
            let this: Retained<Self> = msg_send![super(this), init];
            let center = NSWorkspace::sharedWorkspace().notificationCenter();
            for (selector, name) in [
                (
                    sel!(sessionResigned:),
                    NSWorkspaceSessionDidResignActiveNotification,
                ),
                (
                    sel!(sessionActivated:),
                    NSWorkspaceSessionDidBecomeActiveNotification,
                ),
                (sel!(screensSlept:), NSWorkspaceScreensDidSleepNotification),
                (sel!(screensWoke:), NSWorkspaceScreensDidWakeNotification),
            ] {
                center.addObserver_selector_name_object(&this, selector, Some(name), None);
            }
            this
        }
    }

    fn inactive(&self) -> bool {
        self.ivars().inactive.load(Ordering::Relaxed)
            || self.ivars().screens_asleep.load(Ordering::Relaxed)
    }
}

struct ControllerState {
    model: RefCell<Model>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    interface: RefCell<Option<Interface>>,
    session: Retained<SessionObserver>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ScreenBlockerController"]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerState]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_launch(&self, _: &NSNotification) {
            self.ivars().interface.replace(Some(Interface::new(self)));
            // The timer is on the main run loop. Common modes keep the timer
            // running while the status item's menu is tracking mouse input.
            let timer = unsafe {
                let timer = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                    1.0, self, sel!(timerFired:), None, true,
                );
                NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
                timer
            };
            self.ivars().timer.replace(Some(timer));
            self.tick();
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _: &NSNotification) {
            if let Some(timer) = self.ivars().timer.take() {
                timer.invalidate();
            }
            self.ivars().model.borrow_mut().save();
            let center = NSWorkspace::sharedWorkspace().notificationCenter();
            unsafe { center.removeObserver(&self.ivars().session) };
        }
    }

    impl Controller {
        #[unsafe(method(timerFired:))]
        fn timer_fired(&self, _: &NSTimer) {
            self.tick();
        }

        #[unsafe(method(breakNow:))]
        fn break_now(&self, _: &AnyObject) {
            self.apply(Action::BreakNow);
        }

        #[unsafe(method(snoozeBreak:))]
        fn snooze(&self, _: &AnyObject) {
            self.apply(Action::Snooze);
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _: &AnyObject) {
            let paused = self.ivars().interface.borrow().as_ref().is_some_and(|ui| ui.paused);
            self.apply(if paused { Action::Resume } else { Action::Pause });
        }

        #[unsafe(method(startCycle:))]
        fn start_cycle(&self, _: &AnyObject) {
            self.apply(Action::Start);
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _: &AnyObject) {
            let path = self.ivars().model.borrow().config_path().to_path_buf();
            let file = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            let workspace = NSWorkspace::sharedWorkspace();
            if !workspace.openURL(&file) {
                workspace.activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[file]));
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _: &AnyObject) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        #[unsafe(method(submitExitCode:))]
        fn submit_exit_code(&self, field: &NSTextField) {
            let code = field.stringValue().to_string();
            field.setStringValue(ns_string!(""));
            self.apply(Action::Emergency(code));
        }
    }
);

impl Controller {
    fn new(model: Model, mtm: MainThreadMarker) -> Retained<Self> {
        let state = ControllerState {
            model: RefCell::new(model),
            timer: RefCell::new(None),
            interface: RefCell::new(None),
            session: SessionObserver::new(),
        };
        let this = Self::alloc(mtm).set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }

    fn tick(&self) {
        // kCGAnyInputEventType is the CoreGraphics token for any input event.
        let idle = CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            CGEventType(u32::MAX),
        );
        let view = self
            .ivars()
            .model
            .borrow_mut()
            .tick(idle as u32, self.ivars().session.inactive());
        self.render(view);
    }

    fn apply(&self, action: Action) {
        let view = self.ivars().model.borrow_mut().action(action);
        self.render(view);
    }

    fn render(&self, view: View) {
        if let Some(ui) = self.ivars().interface.borrow_mut().as_mut() {
            ui.update(view, self, self.ivars().session.inactive());
        }
    }
}

struct Interface {
    status_item: Retained<NSStatusItem>,
    detail: Retained<NSMenuItem>,
    break_now: Retained<NSMenuItem>,
    snooze: Retained<NSMenuItem>,
    pause: Retained<NSMenuItem>,
    paused: bool,
    badge: Badge,
    covers: Vec<Cover>,
}

impl Interface {
    fn new(controller: &Controller) -> Self {
        let mtm = controller.mtm();
        let status_item =
            NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = status_item.button(mtm) {
            let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("pause.rectangle"),
                Some(ns_string!("Screen Blocker")),
            );
            button.setImage(symbol.as_deref());
            button.setImagePosition(NSCellImagePosition::ImageLeft);
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let detail = menu_item("Screen Blocker", None, controller);
        detail.setEnabled(false);
        menu.addItem(&detail);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let break_now = menu_item("Break Now", Some(sel!(breakNow:)), controller);
        menu.addItem(&break_now);
        let snooze = menu_item("Snooze", Some(sel!(snoozeBreak:)), controller);
        menu.addItem(&snooze);
        // The first render fills in the length from the settings.
        let pause = menu_item("Pause", Some(sel!(togglePause:)), controller);
        menu.addItem(&pause);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&menu_item(
            "Settings…",
            Some(sel!(openSettings:)),
            controller,
        ));
        menu.addItem(&menu_item(
            "Quit Screen Blocker",
            Some(sel!(quit:)),
            controller,
        ));
        status_item.setMenu(Some(&menu));

        Self {
            status_item,
            detail,
            break_now,
            snooze,
            pause,
            paused: false,
            badge: Badge::new(controller),
            covers: Vec::new(),
        }
    }

    fn update(&mut self, view: View, controller: &Controller, inactive: bool) {
        if let Some(button) = self.status_item.button(controller.mtm()) {
            button.setTitle(&NSString::from_str(&view.status));
            button.setToolTip(Some(&NSString::from_str(&view.detail)));
        }
        self.detail.setTitle(&NSString::from_str(&view.detail));
        self.break_now.setEnabled(view.overlay.is_none());
        self.snooze.setEnabled(view.can_snooze);
        self.pause.setEnabled(view.can_pause);
        self.pause.setTitle(&NSString::from_str(&view.pause_title));
        self.paused = view.paused;
        if view.beep && !inactive {
            NSBeep();
        }

        let screens = NSScreen::screens(controller.mtm());
        if inactive {
            self.badge.hide();
            self.clear_covers();
        } else if let Some(overlay) = view.overlay.as_ref() {
            self.badge.hide();
            self.update_covers(&screens, overlay, controller);
        } else {
            self.clear_covers();
            if let (Some(text), Some(screen)) = (view.badge.as_ref(), screens.firstObject()) {
                self.badge
                    .show(text, view.can_snooze, screen.visibleFrame());
            } else {
                self.badge.hide();
            }
        }
    }

    fn clear_covers(&mut self) {
        for cover in self.covers.drain(..) {
            cover.panel.orderOut(None);
        }
    }

    fn update_covers(
        &mut self,
        screens: &NSArray<NSScreen>,
        overlay: &Overlay,
        controller: &Controller,
    ) {
        let frames: Vec<_> = screens.iter().map(|screen| screen.frame()).collect();
        let needs_controls = overlay.exit_code.is_some();
        let rebuild = self.covers.len() != frames.len()
            || self
                .covers
                .iter()
                .zip(&frames)
                .enumerate()
                .any(|(index, (cover, frame))| {
                    cover.frame != *frame
                        || cover.exit_field.is_some() != (index == 0 && needs_controls)
                        || cover.ready != overlay.start
                });
        if rebuild {
            self.clear_covers();
            self.covers = frames
                .into_iter()
                .enumerate()
                .map(|(index, frame)| {
                    Cover::new(frame, index == 0, needs_controls, overlay.start, controller)
                })
                .collect();
        }
        for cover in &self.covers {
            cover.update(overlay);
            if rebuild {
                cover.panel.orderFrontRegardless();
            }
        }
        if !rebuild {
            return;
        }
        if let Some(first) = self.covers.first() {
            activate(controller.mtm());
            first.panel.makeKeyAndOrderFront(None);
            if let Some(field) = first.exit_field.as_ref() {
                first.panel.makeFirstResponder(Some(field));
            }
        }
    }
}

#[allow(deprecated)]
fn activate(mtm: MainThreadMarker) {
    // This activation API is available on macOS 11–13 as well.
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

fn menu_item(title: &str, action: Option<Sel>, controller: &Controller) -> Retained<NSMenuItem> {
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(controller.mtm()),
            &NSString::from_str(title),
            action,
            ns_string!(""),
        );
        if action.is_some() {
            item.setTarget(Some(controller));
        }
        item
    }
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[name = "ScreenBlockerCoverPanel"]
    #[thread_kind = MainThreadOnly]
    struct CoverPanel;

    impl CoverPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

struct Cover {
    panel: Retained<CoverPanel>,
    frame: NSRect,
    clock: Retained<NSTextField>,
    return_at: Retained<NSTextField>,
    card_title: Retained<NSTextField>,
    card_body: Retained<NSTextField>,
    exit_hint: Option<Retained<NSTextField>>,
    exit_field: Option<Retained<NSTextField>>,
    /// Built for a break that has run its length and waits for Start.
    ready: bool,
    _start: Option<Retained<NSButton>>,
}

impl Cover {
    /// `primary` is the screen that carries the controls: the emergency code
    /// field while the break runs (`exit`), the Start button once it is over
    /// (`ready`).
    fn new(frame: NSRect, primary: bool, exit: bool, ready: bool, controller: &Controller) -> Self {
        let controls = primary && exit && !ready;
        let mtm = controller.mtm();
        let panel: Retained<CoverPanel> = unsafe {
            msg_send![
                CoverPanel::alloc(mtm),
                initWithContentRect: frame,
                styleMask: NSWindowStyleMask::Borderless,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        configure_panel(&panel, NSScreenSaverWindowLevel, false);
        panel.setFrame_display(frame, false);

        let size = frame.size;
        let content = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, size));
        panel.setContentView(Some(&content));
        let tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.47, 0.97, 0.80, 1.0);
        let muted = NSColor::colorWithSRGBRed_green_blue_alpha(0.71, 0.82, 0.81, 1.0);
        let white = NSColor::whiteColor();
        let width = (size.width - 40.0).clamp(120.0, 680.0);
        let x = (size.width - width) / 2.0;
        let layout_scale = (size.height / 550.0).clamp(0.54, 1.0);
        let mid = size.height / 2.0;
        let position = |y, h| rect(x, mid + y * layout_scale, width, h * layout_scale);

        let title = add_label(
            &content,
            position(105.0, 32.0),
            21.0 * layout_scale,
            &tint,
            mtm,
        );
        title.setStringValue(if ready {
            ns_string!("Break over")
        } else {
            ns_string!("Time for a screen break")
        });
        let clock = add_label(
            &content,
            position(12.0, 98.0),
            76.0 * layout_scale,
            &white,
            mtm,
        );
        clock.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            76.0 * layout_scale,
            unsafe { NSFontWeightSemibold },
        )));
        let return_at = add_label(
            &content,
            position(-24.0, 24.0),
            15.0 * layout_scale,
            &muted,
            mtm,
        );
        let card_title = add_label(
            &content,
            position(-78.0, 26.0),
            19.0 * layout_scale,
            &white,
            mtm,
        );
        let card_body = add_label(
            &content,
            position(-150.0, 64.0),
            15.0 * layout_scale,
            &muted,
            mtm,
        );
        card_body.setMaximumNumberOfLines(3);
        card_body.setLineBreakMode(NSLineBreakMode::ByWordWrapping);

        let (exit_hint, exit_field) = if controls {
            let hint = add_label(
                &content,
                position(-184.0, 25.0),
                14.0 * layout_scale,
                &muted,
                mtm,
            );
            let field = NSTextField::initWithFrame(
                NSTextField::alloc(mtm),
                rect(
                    (size.width - 190.0) / 2.0,
                    mid - 218.0 * layout_scale,
                    190.0,
                    28.0,
                ),
            );
            field.setPlaceholderString(Some(ns_string!("Enter code and press Return")));
            field.setAlignment(NSTextAlignment::Center);
            // The target stays alive throughout the app's run loop.
            unsafe {
                field.setTarget(Some(controller));
                field.setAction(Some(sel!(submitExitCode:)));
            }
            content.addSubview(&field);
            (Some(hint), Some(field))
        } else {
            (None, None)
        };

        let start = (primary && ready).then(|| {
            let button = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                rect(
                    (size.width - 190.0) / 2.0,
                    mid - 222.0 * layout_scale,
                    190.0,
                    36.0,
                ),
            );
            button.setTitle(ns_string!("Start"));
            button.setBezelStyle(NSBezelStyle::Push);
            // Return presses the button while the cover is the key window.
            button.setKeyEquivalent(ns_string!("\r"));
            // The target stays alive throughout the app's run loop.
            unsafe {
                button.setTarget(Some(controller));
                button.setAction(Some(sel!(startCycle:)));
            }
            content.addSubview(&button);
            button
        });

        Self {
            panel,
            frame,
            clock,
            return_at,
            card_title,
            card_body,
            exit_hint,
            exit_field,
            ready,
            _start: start,
        }
    }

    fn update(&self, overlay: &Overlay) {
        self.clock
            .setStringValue(&NSString::from_str(&overlay.remaining));
        self.return_at
            .setStringValue(&NSString::from_str(&overlay.back_at));
        self.card_title
            .setStringValue(&NSString::from_str(&overlay.card_title));
        self.card_body
            .setStringValue(&NSString::from_str(&overlay.card_body));
        if let (Some(hint), Some(code)) = (&self.exit_hint, &overlay.exit_code) {
            hint.setStringValue(&NSString::from_str(&format!(
                "Emergency exit code   {code}"
            )));
        }
    }
}

struct Badge {
    panel: Retained<NSPanel>,
    text: Retained<NSTextField>,
    snooze: Retained<NSButton>,
}

impl Badge {
    const WIDTH: f64 = 318.0;
    const HEIGHT: f64 = 64.0;

    fn new(controller: &Controller) -> Self {
        let mtm = controller.mtm();
        let frame = rect(0.0, 0.0, Self::WIDTH, Self::HEIGHT);
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        configure_panel(&panel, NSStatusWindowLevel, true);
        panel.setIgnoresMouseEvents(false);
        let content = NSView::initWithFrame(NSView::alloc(mtm), frame);
        panel.setContentView(Some(&content));
        let tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.82, 0.99, 0.95, 1.0);
        let text = add_label(&content, rect(12.0, 20.0, 186.0, 24.0), 16.0, &tint, mtm);
        let snooze = NSButton::initWithFrame(NSButton::alloc(mtm), rect(204.0, 14.0, 102.0, 34.0));
        snooze.setTitle(ns_string!("Snooze"));
        snooze.setBezelStyle(NSBezelStyle::Push);
        unsafe {
            snooze.setTarget(Some(controller));
            snooze.setAction(Some(sel!(snoozeBreak:)));
        }
        content.addSubview(&snooze);
        Self {
            panel,
            text,
            snooze,
        }
    }

    fn hide(&self) {
        if self.panel.isVisible() {
            self.panel.orderOut(None);
        }
    }

    fn show(&self, text: &str, can_snooze: bool, visible_frame: NSRect) {
        let position = rect(
            visible_frame.origin.x + visible_frame.size.width - Self::WIDTH - 18.0,
            visible_frame.origin.y + 18.0,
            Self::WIDTH,
            Self::HEIGHT,
        );
        if self.panel.frame() != position {
            self.panel.setFrame_display(position, true);
        }
        self.text.setFrame(if can_snooze {
            rect(12.0, 20.0, 186.0, 24.0)
        } else {
            rect(12.0, 20.0, Self::WIDTH - 24.0, 24.0)
        });
        self.text.setStringValue(&NSString::from_str(text));
        self.snooze.setHidden(!can_snooze);
        if !self.panel.isVisible() {
            self.panel.orderFrontRegardless();
        }
    }
}

fn configure_panel(panel: &NSPanel, level: isize, shadow: bool) {
    // Retained owns the panel's lifetime, even if AppKit closes the window.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setHidesOnDeactivate(false);
    panel.setLevel(level);
    panel.setHasShadow(shadow);
    panel.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.035, 0.10, 0.13, 1.0,
    )));
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
}

fn add_label(
    parent: &NSView,
    frame: NSRect,
    size: f64,
    color: &NSColor,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(ns_string!(""), mtm);
    label.setFrame(frame);
    label.setTextColor(Some(color));
    label.setAlignment(NSTextAlignment::Center);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    parent.addSubview(&label);
    label
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}
