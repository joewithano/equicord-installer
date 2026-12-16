//! The window: laid out like Equilotl (frameless dark window, icon + title + metadata row,
//! notice card, "Select a Discord Install", activity log, action buttons, footer links),
//! plus popups, background operations, update checks and the opening animation.

use crate::engine::{self, CommitInfo, LogKind, OpError, UpdateInfo, keys};
use crate::platform::{self, TrayAction};
use crate::theme::{self, *};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Margin, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, UiBuilder, Vec2, ViewportCommand, epaint::Mesh,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TITLE: &str = "Equicord Installer";
const BAR_H: f32 = 34.0;
const PAD: f32 = 36.0;
const SPLASH_TOTAL: f32 = 2850.0;

// ---------------- popups ----------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupKind {
    /// A background operation is waiting on the answer.
    Worker,
    Update,
    Reinject,
    Info,
    Error,
    ExitConfirm,
    TrayHint,
}

struct Popup {
    kind: PopupKind,
    title: String,
    title_color: Color32,
    body: String,
    detail: Option<String>,
    detail_heading: Option<String>,
    buttons: Vec<String>,
    reply: Option<Sender<usize>>,
    update: Option<UpdateInfo>,
}

impl Popup {
    fn new(kind: PopupKind, title: impl Into<String>, body: impl Into<String>, buttons: &[&str]) -> Self {
        Self {
            kind,
            title: title.into(),
            title_color: FG1,
            body: body.into(),
            detail: None,
            detail_heading: None,
            buttons: buttons.iter().map(|s| s.to_string()).collect(),
            reply: None,
            update: None,
        }
    }
    fn detail(mut self, heading: &str, text: impl Into<String>) -> Self {
        self.detail_heading = Some(heading.into());
        self.detail = Some(text.into());
        self
    }
    fn red(mut self) -> Self {
        self.title_color = RED;
        self
    }
}

// ---------------- messages from background threads ----------------

enum Event {
    Status(String),
    Popup(Popup),
    OpDone(String, Color32),
    Refresh,
    LatestKnown(String),
    UpdateChecked { manual: bool, quiet: bool, installed: String, result: Result<UpdateInfo, String> },
}

#[derive(Clone)]
struct Worker {
    tx: Sender<Event>,
    ctx: egui::Context,
}

enum Flow {
    Cancelled,
    Failed(OpError),
}

impl From<OpError> for Flow {
    fn from(e: OpError) -> Self {
        Flow::Failed(e)
    }
}

impl Worker {
    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }
    fn step(&self, text: &str) {
        engine::log(LogKind::Step, format!("== {text}"));
        self.send(Event::Status(text.to_string()));
    }
    /// Shows a popup and waits for the answer (index of the button clicked).
    fn ask(&self, mut popup: Popup) -> usize {
        let (tx, rx) = channel();
        popup.reply = Some(tx);
        let last = popup.buttons.len().saturating_sub(1);
        platform::show_window();
        self.send(Event::Popup(popup));
        rx.recv().unwrap_or(last)
    }
}

// ---------------- the app ----------------

pub struct App {
    tx: Sender<Event>,
    rx: Receiver<Event>,
    tray_rx: Receiver<TrayAction>,
    _tray: Option<platform::Tray>,
    _instance: platform::Instance,
    icon: TextureHandle,
    log: Arc<Mutex<VecDeque<(LogKind, String)>>>,

    started: Instant,
    splash: bool,
    after_start_done: bool,

    app_dir: Option<PathBuf>,
    injected: bool,
    running: bool,

    latest: Option<CommitInfo>,
    fetch_error: Option<String>,
    checking: bool,
    busy: bool,
    status: String,
    status_color: Color32,

    popups: VecDeque<Popup>,
    skipped_sha: Option<String>,
    dismissed_reinject_for: Option<PathBuf>,
    last_update_check: Instant,
    last_local_check: Instant,

    auto_check: bool,
    start_with_windows: bool,
    exiting: bool,
}

pub struct Startup {
    pub tray_start: bool,
    pub instance: platform::Instance,
    pub icon_rgba: Vec<u8>,
    pub icon_size: [u32; 2],
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, s: Startup) -> Self {
        theme::install(&cc.egui_ctx);
        platform::set_hwnd(platform::hwnd_of(cc));

        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = channel();
        let (tray_tx, tray_rx) = channel();

        let log: Arc<Mutex<VecDeque<(LogKind, String)>>> = Arc::new(Mutex::new(VecDeque::new()));
        {
            let log = log.clone();
            let ctx = ctx.clone();
            engine::set_log_sink(Arc::new(move |kind, line| {
                let mut l = log.lock().unwrap();
                l.push_back((kind, line));
                while l.len() > 4000 {
                    l.pop_front();
                }
                ctx.request_repaint();
            }));
        }
        {
            let ctx = ctx.clone();
            let tray_tx = tray_tx.clone();
            platform::listen_for_show(move || {
                let _ = tray_tx.send(TrayAction::Show);
                ctx.request_repaint();
            });
        }
        {
            // Wake the app every 30 s so timed update checks also run while it's hidden in the
            // tray (eframe only runs logic for a hidden window when a repaint is requested).
            let ctx = ctx.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(30));
                ctx.request_repaint();
            });
        }
        let tray = {
            let ctx = ctx.clone();
            platform::create_tray(s.icon_rgba.clone(), s.icon_size[0], s.icon_size[1], tray_tx, move || ctx.request_repaint())
        };

        let image = egui::ColorImage::from_rgba_unmultiplied([s.icon_size[0] as usize, s.icon_size[1] as usize], &s.icon_rgba);
        let icon = ctx.load_texture("app-icon", image, egui::TextureOptions::LINEAR);

        let start_with_windows = engine::flag(keys::START_WITH_WINDOWS, false);
        if start_with_windows {
            engine::set_start_with_windows(true); // keep the path current if the exe moved
        }

        let mut app = Self {
            tx,
            rx,
            tray_rx,
            _tray: tray,
            _instance: s.instance,
            icon,
            log,
            started: Instant::now(),
            splash: !s.tray_start,
            after_start_done: false,
            app_dir: None,
            injected: false,
            running: false,
            latest: None,
            fetch_error: None,
            checking: false,
            busy: false,
            status: "Ready.".into(),
            status_color: GREY2,
            popups: VecDeque::new(),
            skipped_sha: None,
            dismissed_reinject_for: None,
            last_update_check: Instant::now(),
            last_local_check: Instant::now(),
            auto_check: engine::flag(keys::AUTO_CHECK, true),
            start_with_windows,
            exiting: false,
        };
        engine::log(
            LogKind::Info,
            format!("{TITLE} {}. Equicord's files live in {}", engine::VERSION, engine::data_dir().display()),
        );
        app.refresh_state();
        app
    }

    fn worker(&self, ctx: &egui::Context) -> Worker {
        Worker { tx: self.tx.clone(), ctx: ctx.clone() }
    }

    fn refresh_state(&mut self) {
        self.app_dir = engine::phoenix_app_dir();
        self.injected = self.app_dir.as_deref().is_some_and(engine::is_injected);
        self.running = self.app_dir.as_deref().is_some_and(|d| !engine::phoenix_pids(d).is_empty());
    }

    fn installed_commit(&self) -> String {
        engine::get(keys::INSTALLED_COMMIT)
    }

    // ---------------- operations ----------------

    fn start_op(&mut self, ctx: &egui::Context, name: &str, op: fn(&Worker) -> Result<(), Flow>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = name.to_string();
        self.status_color = FG1;
        self.log.lock().unwrap().clear();
        let w = self.worker(ctx);
        std::thread::spawn(move || {
            let (text, color) = match op(&w) {
                Ok(()) => ("Done.".to_string(), GREEN),
                Err(Flow::Cancelled) => ("Cancelled.".to_string(), GREY1),
                Err(Flow::Failed(e)) => {
                    engine::log(LogKind::Error, format!("{}{}", e.message, e.detail.as_ref().map(|d| format!("\n{d}")).unwrap_or_default()));
                    let r = w.ask(
                        Popup::new(
                            PopupKind::Worker,
                            e.message.clone(),
                            "If this issue persists, ask for help in the Equicord support server and include the log below.",
                            &["Ok", "Support Server"],
                        )
                        .red()
                        .detail("Error Information", e.detail.clone().unwrap_or_else(|| "See the Activity log for details.".into())),
                    );
                    if r == 1 {
                        engine::open_url(engine::SUPPORT_URL);
                    }
                    (format!("Failed: {}", e.message), RED)
                }
            };
            w.send(Event::OpDone(text, color));
        });
    }

    fn check_for_updates(&mut self, ctx: &egui::Context, manual: bool, quiet: bool) {
        if self.checking || (self.busy && !manual) {
            return;
        }
        self.checking = true;
        self.last_update_check = Instant::now();
        if manual {
            self.status = "Checking for updates".into();
            self.status_color = FG1;
        }
        let installed = self.installed_commit();
        let w = self.worker(ctx);
        std::thread::spawn(move || {
            let result = engine::check_for_update(&installed).map_err(|e| e.message);
            w.send(Event::UpdateChecked { manual, quiet, installed, result });
        });
    }

    fn prompt_update(&mut self, info: UpdateInfo) {
        if self.popups.iter().any(|p| p.kind == PopupKind::Update) || self.busy {
            return;
        }
        let count = match info.behind {
            Some(n) if n > 0 => format!(" ({n} new change{})", if n == 1 { "" } else { "s" }),
            _ => String::new(),
        };
        let mut popup = Popup::new(
            PopupKind::Update,
            "Update available!",
            format!("A new version of Equicord is available{count}. Would you like to update now?"),
            &["Update Now", "Later"],
        );
        if !info.changes.is_empty() {
            let mut lines: Vec<String> = info.changes.iter().take(10).map(|c| format!("•  {c}")).collect();
            if info.changes.len() > 10 {
                lines.push(format!("+ {} more", info.changes.len() - 10));
            }
            popup = popup.detail("What's new", lines.join("\n"));
        }
        popup.update = Some(info);
        platform::show_window();
        self.popups.push_back(popup);
    }

    /// Discord Phoenix replaces its files when it updates itself, which drops Equicord.
    fn check_reinject(&mut self) {
        if self.busy || !self.popups.is_empty() {
            return;
        }
        let Some(dir) = self.app_dir.clone() else { return };
        if !engine::flag(keys::WANT_INJECTED, false) || self.installed_commit().is_empty() {
            return;
        }
        if engine::is_injected(&dir) || self.dismissed_reinject_for.as_ref() == Some(&dir) {
            return;
        }
        platform::show_window();
        self.popups.push_back(Popup::new(
            PopupKind::Reinject,
            "Discord Phoenix updated",
            "Discord updated itself and Equicord is no longer installed in it. Would you like to install it again?",
            &["Reinstall", "Later"],
        ));
    }

    fn popup_answered(&mut self, ctx: &egui::Context, popup: Popup, answer: usize) {
        match popup.kind {
            PopupKind::Worker => {
                if let Some(r) = popup.reply {
                    let _ = r.send(answer);
                }
            }
            PopupKind::Update => {
                if answer == 0 {
                    self.start_op(ctx, "Updating", |w| install_flow(w, false));
                } else if let Some(info) = popup.update {
                    self.skipped_sha = Some(info.latest.sha);
                }
            }
            PopupKind::Reinject => {
                if answer == 0 {
                    self.start_op(ctx, "Reinstalling", |w| install_flow(w, false));
                } else {
                    self.dismissed_reinject_for = self.app_dir.clone();
                }
            }
            PopupKind::Error => {
                if answer == 1 {
                    engine::open_url(engine::SUPPORT_URL);
                }
            }
            PopupKind::ExitConfirm => {
                if answer == 0 {
                    engine::kill_running();
                    self.exiting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            PopupKind::TrayHint => {
                engine::set_flag(keys::TRAY_HINT_SHOWN, true);
                platform::hide_window();
            }
            PopupKind::Info => {}
        }
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Status(s) => {
                    self.status = s;
                    self.status_color = FG1;
                }
                Event::Popup(p) => self.popups.push_back(p),
                Event::OpDone(s, c) => {
                    self.busy = false;
                    self.status = s;
                    self.status_color = c;
                    self.refresh_state();
                }
                Event::Refresh => self.refresh_state(),
                Event::LatestKnown(sha) => {
                    if self.latest.as_ref().is_none_or(|l| l.sha != sha) {
                        self.latest = Some(CommitInfo { sha, title: String::new() });
                    }
                }
                Event::UpdateChecked { manual, quiet, installed, result } => {
                    self.checking = false;
                    if manual && !self.busy {
                        let failed = result.is_err();
                        self.status = if failed { "Update check failed.".into() } else { "Ready.".into() };
                        self.status_color = if failed { RED } else { GREY2 };
                    }
                    match result {
                        Err(e) => {
                            self.fetch_error = Some(e.clone());
                            if manual && !quiet {
                                self.popups.push_back(
                                    Popup::new(
                                        PopupKind::Error,
                                        "Couldn't check for updates",
                                        "If this issue persists, ask for help in the Equicord support server.",
                                        &["Ok", "Support Server"],
                                    )
                                    .red()
                                    .detail("Error Information", e),
                                );
                            }
                        }
                        Ok(info) => {
                            self.fetch_error = None;
                            self.latest = Some(info.latest.clone());
                            if quiet {
                                continue;
                            }
                            if installed.is_empty() {
                                if manual {
                                    self.popups.push_back(Popup::new(
                                        PopupKind::Info,
                                        "Equicord isn't installed yet",
                                        format!("Press Install to download, build and install the latest Equicord ({}).", info.latest.short()),
                                        &["Ok"],
                                    ));
                                }
                            } else if info.latest.sha != installed {
                                if manual || self.skipped_sha.as_deref() != Some(info.latest.sha.as_str()) {
                                    self.prompt_update(info);
                                }
                            } else if manual {
                                self.popups.push_back(Popup::new(
                                    PopupKind::Info,
                                    "You're up to date!",
                                    format!("Equicord {} is the newest build on the dev branch.", info.latest.short()),
                                    &["Ok"],
                                ));
                            }
                        }
                    }
                }
            }
        }
        while let Ok(a) = self.tray_rx.try_recv() {
            match a {
                TrayAction::Show => {}
                TrayAction::CheckUpdates => self.check_for_updates(ctx, true, false),
                TrayAction::Exit => self.request_exit(ctx),
            }
        }
    }

    fn request_exit(&mut self, ctx: &egui::Context) {
        if self.busy {
            platform::show_window();
            self.popups.push_back(Popup::new(
                PopupKind::ExitConfirm,
                "A task is still running",
                "Stop it and exit? The next Install will pick up where it left off.",
                &["Stop and Exit", "Cancel"],
            ));
            return;
        }
        self.exiting = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn timers(&mut self, ctx: &egui::Context) {
        let since_start = self.started.elapsed();
        if !self.after_start_done && since_start > Duration::from_millis(if self.splash { 3000 } else { 1200 }) {
            self.after_start_done = true;
            self.check_reinject();
            if self.auto_check {
                self.check_for_updates(ctx, false, false);
            } else {
                self.check_for_updates(ctx, false, true);
            }
        }
        if self.auto_check && self.last_update_check.elapsed() > Duration::from_secs(3600) {
            self.check_for_updates(ctx, false, false);
        }
        if !self.busy && self.last_local_check.elapsed() > Duration::from_secs(120) {
            self.last_local_check = Instant::now();
            self.refresh_state();
            self.check_reinject();
        }
        // Keep ticking (also while hidden in the tray) so timed checks run.
        ctx.request_repaint_after(Duration::from_secs(20));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);
        self.timers(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            if self.busy {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.request_exit(ctx);
            } else if self.auto_check {
                // Keep running in the tray so update checks continue.
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                if !engine::flag(keys::TRAY_HINT_SHOWN, false) {
                    if !self.popups.iter().any(|p| p.kind == PopupKind::TrayHint) {
                        self.popups.push_back(Popup::new(
                            PopupKind::TrayHint,
                            "Still running in the tray",
                            "Equicord Installer will keep checking for updates and let you know when one is ready. Right-click its tray icon and choose Exit to close it completely.",
                            &["Got it"],
                        ));
                    }
                } else {
                    platform::hide_window();
                }
            }
        }
        if self.exiting {
            engine::kill_running();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(full, 0.0, BG1);

        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let modal_open = !self.popups.is_empty();

        self.window_chrome(ui, &ctx, full, maximized);
        self.header(ui, full);
        let mut y = full.top() + BAR_H + 2.0 + 70.0 + 14.0;
        let inner = Rect::from_min_max(Pos2::new(full.left() + PAD, y), Pos2::new(full.right() - PAD, full.bottom()));
        y += self.notice(ui, inner.width(), Pos2::new(inner.left(), y)) + 18.0;

        // Section heading + refresh
        painter.text(Pos2::new(inner.left(), y + 20.0), Align2::LEFT_CENTER, "Select a Discord Install", semi(28.0), FG1);
        let refresh = Rect::from_min_size(Pos2::new(inner.right() - 112.0, y + 3.0), Vec2::new(112.0, 34.0));
        if button(ui, refresh, "refresh", "Refresh", None, !self.busy, semi(18.0), BG1)
            .on_hover_text("Re-scan for Discord Phoenix")
            .clicked()
        {
            self.refresh_state();
            self.check_reinject();
        }
        y += 40.0;
        painter.hline(inner.x_range(), y + 2.0, Stroke::new(1.0, border_on(BG1)));
        y += 12.0;
        self.install_row(ui, Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 36.0)));
        y += 36.0 + 16.0;

        // Bottom: footer + buttons
        let footer_h = 30.0;
        let footer_y = full.bottom() - 20.0 - footer_h;
        let btn_h = 52.0;
        let btn_y = footer_y - 12.0 - btn_h;
        let activity = Rect::from_min_max(Pos2::new(inner.left(), y), Pos2::new(inner.right(), (btn_y - 18.0).max(y + 80.0)));
        self.activity(ui, activity);
        self.action_buttons(ui, &ctx, Rect::from_min_size(Pos2::new(inner.left(), btn_y), Vec2::new(inner.width(), btn_h)));
        self.footer(ui, Rect::from_min_size(Pos2::new(inner.left(), footer_y), Vec2::new(inner.width(), footer_h)));

        if !maximized {
            painter.rect_stroke(full, 0.0, Stroke::new(1.0, border_on(BG1)), StrokeKind::Inside);
        }

        if modal_open {
            self.show_popup(&ctx);
        }
        if self.splash {
            self.draw_splash(&ctx, full);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(BG1).to_array()
    }
}

// ---------------- drawing ----------------

impl App {
    fn window_chrome(&mut self, ui: &mut Ui, ctx: &egui::Context, full: Rect, maximized: bool) {
        let painter = ui.painter().clone();
        let bw = 46.0;
        let mut buttons_rect = full;
        buttons_rect.set_left(full.right() - bw * 3.0);
        buttons_rect.set_bottom(full.top() + BAR_H);

        // Resize from the edges (frameless window)
        let mut on_edge = false;
        if !maximized {
            if let Some(p) = ctx.input(|i| i.pointer.hover_pos()) {
                let m = 6.0;
                let (l, r, t, b) = (p.x < full.left() + m, p.x > full.right() - m, p.y < full.top() + m, p.y > full.bottom() - m);
                let dir = match (l, r, t, b) {
                    (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
                    (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
                    (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
                    (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
                    (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
                    (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
                    (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
                    (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
                    _ => None,
                };
                if let Some((dir, cursor)) = dir {
                    on_edge = true;
                    ctx.set_cursor_icon(cursor);
                    if ctx.input(|i| i.pointer.primary_pressed()) {
                        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
                    }
                }
            }
        }

        // Drag area
        let drag_rect = Rect::from_min_max(full.min, Pos2::new(buttons_rect.left(), full.top() + BAR_H));
        let drag = ui.interact(drag_rect, Id::unique("titlebar"), Sense::click_and_drag());
        if !on_edge {
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }

        // Minimize / maximize / close
        for i in 0..3 {
            let r = Rect::from_min_size(Pos2::new(buttons_rect.left() + bw * i as f32, full.top()), Vec2::new(bw, BAR_H));
            let resp = ui.interact(r, Id::unique(("titlebtn", i)), Sense::click());
            let hover = resp.hovered();
            if hover {
                painter.rect_filled(r, 0.0, if i == 2 { RED } else { BG3 });
            }
            let c = r.center();
            let rr = 5.0;
            let stroke = Stroke::new(1.0, if hover && i == 2 { FG1 } else { FG0 });
            match i {
                0 => {
                    painter.hline(c.x - rr..=c.x + rr, c.y, stroke);
                }
                1 => {
                    painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(rr * 2.0)), 0.0, stroke, StrokeKind::Middle);
                }
                _ => {
                    painter.line_segment([c + Vec2::new(-rr, -rr), c + Vec2::new(rr, rr)], stroke);
                    painter.line_segment([c + Vec2::new(-rr, rr), c + Vec2::new(rr, -rr)], stroke);
                }
            }
            if resp.clicked() {
                match i {
                    0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                    _ => ctx.send_viewport_cmd(ViewportCommand::Close),
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, full: Rect) {
        let painter = ui.painter().clone();
        let top = full.top() + BAR_H + 2.0;
        let icon_rect = Rect::from_min_size(Pos2::new(full.left() + PAD, top + 4.0), Vec2::splat(60.0));
        painter.image(self.icon.id(), icon_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        let tx = icon_rect.right() + 16.0;
        let title_font = semi(40.0);
        let title_h = title_font.size * 1.21;
        painter.text(Pos2::new(tx, top), Align2::LEFT_TOP, TITLE, title_font, FG1);

        // Metadata row
        let y = top + title_h + 6.0;
        let h = 26.0;
        let mut x = tx;
        let f = regular(18.0);
        let fs = semi(18.0);
        let label = |ui: &mut Ui, x: &mut f32, s: &str, c: Color32, font: FontId| {
            let r = ui.painter().text(Pos2::new(*x, y + h / 2.0), Align2::LEFT_CENTER, s, font, c);
            *x = r.right() + 8.0;
        };
        let divider = |ui: &mut Ui, x: &mut f32| {
            let r = ui.painter().text(Pos2::new(*x, y + h / 2.0), Align2::LEFT_CENTER, "|", regular(18.0), GREY0);
            *x = r.right() + 8.0;
        };
        let link = |ui: &mut Ui, x: &mut f32, s: &str, url: String, id: &str| {
            let galley = ui.painter().layout_no_wrap(s.to_string(), semi(18.0), FG1);
            let r = Rect::from_min_size(Pos2::new(*x - 4.0, y), Vec2::new(galley.size().x + 8.0, h));
            let resp = ui.interact(r, Id::unique(id), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 6.0, blend(FG1, BG1, 0x28 as f32 / 255.0));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.painter().galley(Pos2::new(*x, y + (h - galley.size().y) / 2.0), galley.clone(), FG1);
            if resp.on_hover_text(&url).clicked() {
                engine::open_url(&url);
            }
            *x += galley.size().x + 8.0;
        };

        label(ui, &mut x, &format!("Installer v{}", engine::VERSION), GREY2, f.clone());
        divider(ui, &mut x);
        let installed = self.installed_commit();
        if self.checking && self.latest.is_none() {
            label(ui, &mut x, "Checking latest Equicord build...", GREY1, f.clone());
            divider(ui, &mut x);
        } else if self.fetch_error.is_some() && self.latest.is_none() {
            label(ui, &mut x, "Offline / GitHub fetch failed", RED, fs.clone());
            divider(ui, &mut x);
        } else if let Some(latest) = self.latest.clone() {
            label(ui, &mut x, "Latest Equicord:", GREY2, f.clone());
            link(ui, &mut x, latest.short(), format!("{}/commit/{}", engine::REPO_URL, latest.sha), "latest-link");
            if installed == latest.sha {
                label(ui, &mut x, "(Up to date)", GREEN, f.clone());
            } else if !installed.is_empty() {
                label(ui, &mut x, "(Update available)", YELLOW, fs.clone());
            }
            divider(ui, &mut x);
        }
        label(ui, &mut x, "Installed:", GREY2, f.clone());
        if installed.is_empty() {
            label(ui, &mut x, "Not installed", GREY1, f);
        } else {
            let short = installed[..installed.len().min(7)].to_string();
            link(ui, &mut x, &short, format!("{}/commit/{installed}", engine::REPO_URL), "installed-link");
        }
    }

    /// The "Unofficial Installer" callout card. Returns its height.
    fn notice(&mut self, ui: &mut Ui, width: f32, at: Pos2) -> f32 {
        let painter = ui.painter().clone();
        let wrap = width - 36.0;
        let title = painter.layout(" Unofficial Installer".trim().to_string(), semi(20.0), YELLOW, wrap);
        let body = painter.layout(
            "This app isn't made, endorsed or supported by the Equicord developers, and I don't work with them. \
             Equicord for Discord Phoenix has no releases yet, so this app builds it from the dev branch on GitHub, \
             and a Discord update can break a feature until it's fixed. For Equicord's official installer, use Equilotl."
                .to_string(),
            regular(20.0),
            GREY2,
            wrap,
        );
        let h = 14.0 * 2.0 + title.size().y + 4.0 + body.size().y;
        let rect = Rect::from_min_size(at, Vec2::new(width, h));
        painter.rect_filled(rect, 12.0, BG_CARD);
        painter.rect_stroke(rect, 12.0, Stroke::new(1.0, BG3), StrokeKind::Inside);
        let ty = at.y + 14.0;
        painter.galley(Pos2::new(at.x + 18.0, ty), title.clone(), YELLOW);
        painter.galley(Pos2::new(at.x + 18.0, ty + title.size().y + 4.0), body, GREY2);
        h
    }

    fn install_row(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        let Some(dir) = self.app_dir.clone() else {
            painter.text(
                Pos2::new(rect.left(), rect.center().y),
                Align2::LEFT_CENTER,
                "No Discord Phoenix install found. You first need to install Discord Phoenix, then press Refresh.",
                regular(22.0),
                FG0,
            );
            return;
        };
        let d = 22.0;
        let c = Pos2::new(rect.left() + d / 2.0 + 1.0, rect.center().y);
        painter.circle_filled(c, d / 2.0, BG3);
        painter.circle_filled(c, d * 0.21, FG1);
        let mut x = rect.left() + d + 10.0;
        let r = painter.text(Pos2::new(x, c.y), Align2::LEFT_CENTER, engine::channel_label(&dir), semi(20.0), FG0);
        x = r.right() + 10.0;
        if self.injected {
            let r = painter.text(Pos2::new(x, c.y), Align2::LEFT_CENTER, "[Equicord Installed]", semi(18.0), GREEN);
            x = r.right() + 10.0;
        }
        if self.running {
            let r = painter.text(Pos2::new(x, c.y), Align2::LEFT_CENTER, "[Running]", semi(18.0), BLUE);
            x = r.right() + 10.0;
        }
        let mut path = dir.display().to_string();
        let avail = rect.right() - x;
        while path.chars().count() > 8 && painter.layout_no_wrap(path.clone(), regular(20.0), GREY1).size().x > avail {
            path = format!("...{}", path.chars().skip(4).collect::<String>());
        }
        painter.text(Pos2::new(x, c.y), Align2::LEFT_CENTER, path, regular(20.0), GREY1);
    }

    fn activity(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 12.0, BG_CARD);
        painter.rect_stroke(rect, 12.0, Stroke::new(1.0, BG3), StrokeKind::Inside);
        let head_h = 44.0;
        let cy = rect.top() + head_h / 2.0;
        let mut x = rect.left() + 18.0;
        let r = painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, "Activity", semi(18.0), FG1);
        x = r.right() + 12.0;
        let r = painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, "|", regular(18.0), GREY0);
        x = r.right() + 12.0;
        let mut status = self.status.clone();
        if self.busy || (self.checking && self.status.starts_with("Checking")) {
            let dots = ((self.started.elapsed().as_millis() / 400) % 4) as usize;
            status.push_str(&".".repeat(dots));
            ui.ctx().request_repaint_after(Duration::from_millis(400));
        }
        painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, status, semi(18.0), self.status_color);
        painter.hline(rect.left() + 18.0..=rect.right() - 18.0, rect.top() + head_h - 2.0, Stroke::new(1.0, border_on(BG_CARD)));

        let body = Rect::from_min_max(Pos2::new(rect.left() + 18.0, rect.top() + head_h + 6.0), Pos2::new(rect.right() - 10.0, rect.bottom() - 10.0));
        let lines: Vec<(LogKind, String)> = self.log.lock().unwrap().iter().cloned().collect();
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (kind, line) in lines.iter().skip(lines.len().saturating_sub(2000)) {
                    let color = match kind {
                        LogKind::Command => BLUE,
                        LogKind::Step => FG1,
                        LogKind::Error => RED,
                        LogKind::Info => GREY0,
                        LogKind::Output => GREY1,
                    };
                    ui.add(egui::Label::new(egui::RichText::new(line).font(mono(12.5)).color(color)).wrap());
                }
            });
        });
    }

    fn action_buttons(&mut self, ui: &mut Ui, ctx: &egui::Context, rect: Rect) {
        let gap = 10.0;
        let w = (rect.width() - gap * 3.0) / 4.0;
        let has_discord = self.app_dir.is_some();
        let cell = |i: usize| Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (w + gap), rect.top()), Vec2::new(w, rect.height()));
        let install_tip = if has_discord { "Build the latest Equicord and install it into Discord Phoenix" } else { "Install Discord Phoenix first" };
        if button(ui, cell(0), "install", "Install", Some(FG1), !self.busy && has_discord, semi(20.0), BG1).on_hover_text(install_tip).clicked() {
            self.start_op(ctx, "Installing", |w| install_flow(w, false));
        }
        if button(ui, cell(1), "repair", "Reinstall / Repair", None, !self.busy && has_discord, semi(20.0), BG1)
            .on_hover_text("Fetch the latest source, rebuild everything and reinstall")
            .clicked()
        {
            self.start_op(ctx, "Repairing", |w| install_flow(w, true));
        }
        let can_uninstall = has_discord && (self.injected || !self.installed_commit().is_empty());
        if button(ui, cell(2), "uninstall", "Uninstall", None, !self.busy && can_uninstall, semi(20.0), BG1)
            .on_hover_text("Remove Equicord from Discord Phoenix")
            .clicked()
        {
            self.start_op(ctx, "Uninstalling", uninstall_flow);
        }
        if button(ui, cell(3), "check", "Check for Updates", None, !self.busy && !self.checking, semi(20.0), BG1)
            .on_hover_text("Ask GitHub whether a newer Equicord build exists")
            .clicked()
        {
            self.check_for_updates(ctx, true, false);
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().clone();
        let links = [
            ("equicord.org", engine::WEBSITE.to_string()),
            ("Support", engine::SUPPORT_URL.to_string()),
            ("GitHub", format!("{}/tree/{}", engine::REPO_URL, engine::BRANCH)),
            ("Open Folder", engine::data_dir().display().to_string()),
        ];
        let mut x = rect.left() - 6.0;
        for (i, (text, url)) in links.iter().enumerate() {
            let galley = painter.layout_no_wrap(text.to_string(), regular(18.0), FG1);
            let r = Rect::from_center_size(Pos2::new(x + galley.size().x / 2.0 + 6.0, rect.center().y), galley.size() + Vec2::new(12.0, 6.0));
            let resp = ui.interact(r, Id::unique(("footer", i)), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, 6.0, blend(FG1, BG1, 0x28 as f32 / 255.0));
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            painter.galley(r.center() - galley.size() / 2.0, galley.clone(), FG1);
            let tip = if i == 3 { "Open the folder where Equicord's source and build live".to_string() } else { url.clone() };
            if resp.on_hover_text(tip).clicked() {
                if i == 3 {
                    let _ = std::fs::create_dir_all(engine::data_dir());
                }
                engine::open_url(url);
            }
            x = r.right();
            if i + 1 < links.len() {
                let d = painter.text(Pos2::new(x + 5.0, rect.center().y), Align2::LEFT_CENTER, "|", regular(18.0), GREY0);
                x = d.right() + 5.0;
            }
        }

        // Toggles, right-aligned
        let mut rx = rect.right();
        let startup_w = toggle_width(ui, "Start with Windows");
        rx -= startup_w;
        if toggle(ui, Pos2::new(rx, rect.center().y), "startup", "Start with Windows", &mut self.start_with_windows) {
            engine::set_flag(keys::START_WITH_WINDOWS, self.start_with_windows);
            engine::set_start_with_windows(self.start_with_windows);
        }
        rx -= 22.0 + toggle_width(ui, "Check for updates automatically");
        if toggle(ui, Pos2::new(rx, rect.center().y), "autocheck", "Check for updates automatically", &mut self.auto_check) {
            engine::set_flag(keys::AUTO_CHECK, self.auto_check);
        }
    }

    fn show_popup(&mut self, ctx: &egui::Context) {
        let Some(popup) = self.popups.front() else { return };
        let mut answer: Option<usize> = None;
        let frame = egui::Frame::new()
            .fill(BG0)
            .stroke(Stroke::new(1.0, border_on(BG0)))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(30));
        egui::Modal::new(Id::unique("popup"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(190))
            .show(ctx, |ui| {
                let width = 540.0;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                ui.add(egui::Label::new(egui::RichText::new(&popup.title).font(semi(30.0)).color(popup.title_color)).wrap());
                if !popup.body.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(&popup.body).font(regular(20.0)).color(GREY2)).wrap());
                }
                if let Some(detail) = &popup.detail {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0, BG3))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.set_width(width - 28.0);
                            if let Some(h) = &popup.detail_heading {
                                ui.label(egui::RichText::new(h).font(semi(18.0)).color(GREY1));
                            }
                            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(detail).font(regular(18.0)).color(FG0)).wrap());
                            });
                        });
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    for (i, label) in popup.buttons.iter().enumerate() {
                        let text_w = ui.painter().layout_no_wrap(label.clone(), semi(20.0), FG1).size().x;
                        let size = Vec2::new((text_w + 44.0).max(125.0), 42.0);
                        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                        if button(ui, rect, &format!("popup-btn-{i}"), label, if i == 0 { Some(FG1) } else { None }, true, semi(20.0), BG0).clicked() {
                            answer = Some(i);
                        }
                    }
                });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    answer = Some(0);
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(popup.buttons.len().saturating_sub(1));
                }
            });
        if let Some(a) = answer {
            let popup = self.popups.pop_front().unwrap();
            self.popup_answered(ctx, popup, a);
        }
    }

    /// Opening animation: the emblem spins/scales into the center, rings pulse out, the name
    /// fades in and holds, then the emblem glides into its header slot as the splash fades.
    fn draw_splash(&mut self, ctx: &egui::Context, full: Rect) {
        let t = self.started.elapsed().as_secs_f32() * 1000.0;
        let skip = ctx.input(|i| i.pointer.any_pressed() || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
        if t >= SPLASH_TOTAL || skip {
            self.splash = false;
            return;
        }
        ctx.request_repaint();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("splash")));
        let fade = 1.0 - ease_in_out(phase(t, 2450.0, SPLASH_TOTAL));
        painter.rect_filled(full, 0.0, with_alpha(BG1, fade));

        let big = 150.0;
        let center = Pos2::new(full.center().x, full.center().y - 30.0);
        let move_t = ease_in_out(phase(t, 2150.0, 2650.0));

        // Soft glow
        let glow = ease_out_cubic(phase(t, 0.0, 600.0)) * (1.0 - move_t) * fade;
        if glow > 0.01 {
            for i in 0..24 {
                let f = i as f32 / 24.0;
                let r = 230.0 * (1.0 - f);
                painter.circle_filled(center, r, Color32::from_white_alpha((2.2 * glow * f) as u8 + 1).gamma_multiply(glow));
            }
        }
        // Rings
        for i in 0..2 {
            let rp = phase(t, 250.0 + i as f32 * 220.0, 1050.0 + i as f32 * 220.0);
            if rp <= 0.0 || rp >= 1.0 {
                continue;
            }
            let r = lerp(big * 0.52, big * 1.15, ease_out_cubic(rp));
            let a = 120.0 * (1.0 - rp) * (1.0 - rp) * fade;
            painter.circle_stroke(center, r, Stroke::new(2.0, Color32::from_white_alpha(a as u8)));
        }
        // Emblem
        let pop = phase(t, 0.0, 750.0);
        let scale = if pop <= 0.0 { 0.0 } else { ease_out_back(pop) };
        let angle = (1.0 - ease_out_cubic(pop)) * -300f32.to_radians();
        let header = Pos2::new(full.left() + PAD + 30.0, full.top() + BAR_H + 2.0 + 4.0 + 30.0);
        let size = lerp(big * scale, 60.0, move_t);
        let pos = Pos2::new(lerp(center.x, header.x, move_t), lerp(center.y, header.y, move_t));
        let alpha = (pop * 3.0).min(1.0);
        if size > 1.0 {
            rotated_image(&painter, self.icon.id(), pos, size, angle, Color32::from_white_alpha((255.0 * alpha) as u8));
        }
        // Title + subtitle
        let text_in = ease_out_cubic(phase(t, 420.0, 850.0));
        let text_out = 1.0 - ease_in_out(phase(t, 2100.0, 2350.0));
        let ta = text_in * text_out * fade;
        if ta > 0.01 {
            let ty = center.y + big / 2.0 + 34.0 + (1.0 - text_in) * 14.0;
            let r = painter.text(Pos2::new(center.x, ty), Align2::CENTER_TOP, TITLE, semi(40.0), with_alpha(FG1, ta));
            let sub = ease_out_cubic(phase(t, 560.0, 950.0)) * text_out * fade;
            painter.text(
                Pos2::new(center.x, r.bottom() + 6.0),
                Align2::CENTER_TOP,
                "Unofficial installer for Equicord on Discord Phoenix",
                regular(18.0),
                with_alpha(GREY1, sub),
            );
        }
    }
}

// ---------------- widgets ----------------

/// Equilotl-style button: filled accent (accentButton) or outlined dark (secondaryButton).
#[allow(clippy::too_many_arguments)]
fn button(ui: &mut Ui, rect: Rect, id: &str, text: &str, accent: Option<Color32>, enabled: bool, font: FontId, bg: Color32) -> egui::Response {
    let resp = ui.interact(rect, Id::unique(("btn", id)), if enabled { Sense::click() } else { Sense::hover() });
    let hover = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (mut fill, mut text_c, border) = match accent {
        Some(a) => (if pressed { accent_active(a) } else if hover { accent_hover(a) } else { a }, text_on(a), false),
        None => (if pressed { BG5 } else if hover { BG3 } else { BG_CARD }, GREY2, true),
    };
    if !enabled {
        fill = blend(fill, bg, 0.55);
        text_c = blend(text_c, fill, 0.55);
    }
    let p = ui.painter();
    p.rect_filled(rect, 10.0, fill);
    if border {
        let b = if enabled { border_on(bg) } else { blend(border_on(bg), bg, 0.6) };
        p.rect_stroke(rect, 10.0, Stroke::new(1.0, b), StrokeKind::Inside);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, text_c);
    if hover {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if enabled { resp } else { resp.on_disabled_hover_ui(|_| {}) }
}

fn toggle_width(ui: &Ui, text: &str) -> f32 {
    20.0 + 8.0 + ui.painter().layout_no_wrap(text.to_string(), regular(18.0), FG0).size().x + 2.0
}

/// ImGui-style checkbox. Returns true when toggled.
fn toggle(ui: &mut Ui, left_center: Pos2, id: &str, text: &str, value: &mut bool) -> bool {
    let w = toggle_width(ui, text);
    let rect = Rect::from_min_size(Pos2::new(left_center.x, left_center.y - 13.0), Vec2::new(w, 26.0));
    let resp = ui.interact(rect, Id::unique(("toggle", id)), Sense::click());
    let p = ui.painter();
    let bx = Rect::from_min_size(Pos2::new(rect.left(), left_center.y - 10.0), Vec2::splat(20.0));
    p.rect_filled(bx, 6.0, if resp.hovered() { BG5 } else { BG3 });
    if *value {
        let s = Stroke::new(2.2, FG1);
        let a = bx.min + Vec2::new(20.0 * 0.25, 20.0 * 0.52);
        let b = bx.min + Vec2::new(20.0 * 0.43, 20.0 * 0.70);
        let c = bx.min + Vec2::new(20.0 * 0.76, 20.0 * 0.32);
        p.line_segment([a, b], s);
        p.line_segment([b, c], s);
    }
    p.text(Pos2::new(bx.right() + 8.0, left_center.y), Align2::LEFT_CENTER, text, regular(18.0), FG0);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *value = !*value;
        return true;
    }
    false
}

fn rotated_image(painter: &egui::Painter, tex: egui::TextureId, center: Pos2, size: f32, angle: f32, tint: Color32) {
    let mut mesh = Mesh::with_texture(tex);
    let (s, c) = angle.sin_cos();
    let h = size / 2.0;
    let corners = [(-h, -h, 0.0, 0.0), (h, -h, 1.0, 0.0), (h, h, 1.0, 1.0), (-h, h, 0.0, 1.0)];
    for (x, y, u, v) in corners {
        let p = Pos2::new(center.x + x * c - y * s, center.y + x * s + y * c);
        mesh.vertices.push(egui::epaint::Vertex { pos: p, uv: Pos2::new(u, v), color: tint });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

// ---------------- easing ----------------

fn phase(t: f32, start: f32, end: f32) -> f32 {
    ((t - start) / (end - start)).clamp(0.0, 1.0)
}
fn ease_out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - x).powi(3)
}
fn ease_in_out(x: f32) -> f32 {
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}
fn ease_out_back(x: f32) -> f32 {
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---------------- the install / uninstall flows (background thread) ----------------

fn install_flow(w: &Worker, force_rebuild: bool) -> Result<(), Flow> {
    let Some(dir) = engine::phoenix_app_dir() else {
        return Err(OpError::with_detail("Discord Phoenix wasn't found.", "Install Discord Phoenix first, then press Refresh.").into());
    };

    w.step("Checking build tools");
    let missing = engine::missing_prereqs();
    if !missing.is_empty() {
        let list = missing.iter().map(|p| format!("•  {}  —  {}", p.name, p.why)).collect::<Vec<_>>().join("\n");
        let r = w.ask(
            Popup::new(
                PopupKind::Worker,
                "Build tools needed",
                "Equicord is built from source on your PC, so these tools have to be installed first. They'll be installed with winget, and Windows may ask for permission.",
                &["Install Them", "Cancel"],
            )
            .detail("Missing", list),
        );
        if r != 0 {
            return Err(Flow::Cancelled);
        }
        for p in &missing {
            w.step(&format!("Installing {}", p.name));
            engine::install_prereq(p)?;
        }
        let still = engine::missing_prereqs();
        if !still.is_empty() {
            return Err(OpError::with_detail(
                format!("Some build tools still aren't available: {}", still.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")),
                "If they were just installed, restart your PC so Windows finishes setting them up, then press Install again.",
            )
            .into());
        }
    }

    w.step(if engine::repo_exists() { "Fetching the latest Equicord" } else { "Downloading Equicord" });
    engine::sync_repo()?;
    let head = engine::local_head().ok_or_else(|| OpError::new("Couldn't read the downloaded source."))?;
    w.send(Event::LatestKnown(head.clone()));

    let need_build = force_rebuild || engine::get(keys::BUILT_COMMIT) != head || !engine::injector_exe().exists() || !engine::loader_dll().exists();
    if need_build {
        engine::set(keys::BUILT_COMMIT, "");
        w.step("Building Equicord (the first build can take 10+ minutes)");
        engine::build()?;
        engine::set(keys::BUILT_COMMIT, &head);
    } else {
        engine::log(LogKind::Info, format!("Build for {} is already up to date, skipping the build.", &head[..7.min(head.len())]));
    }

    let was_running = ask_to_close(w, &dir, "Discord Phoenix needs to close so Equicord can be installed into it.")?;
    w.step("Installing into Discord Phoenix");
    engine::inject(engine::flag(keys::BRANDING, true))?;
    engine::set(keys::INSTALLED_COMMIT, &head);
    engine::set_flag(keys::WANT_INJECTED, true);
    w.send(Event::Refresh);
    let r = w.ask(Popup::new(
        PopupKind::Worker,
        "Installed!",
        "Equicord was successfully installed!",
        &[if was_running { "Relaunch Now" } else { "Launch Discord" }, "Not Now"],
    ));
    if r == 0 {
        engine::launch_phoenix(&dir);
    }
    Ok(())
}

fn uninstall_flow(w: &Worker) -> Result<(), Flow> {
    let Some(dir) = engine::phoenix_app_dir() else {
        return Err(OpError::new("Discord Phoenix wasn't found.").into());
    };
    let was_running = ask_to_close(w, &dir, "Discord Phoenix needs to close so Equicord can be removed from it.")?;
    w.step("Removing Equicord");
    engine::uninject()?;
    engine::set_flag(keys::WANT_INJECTED, false);
    engine::set(keys::INSTALLED_COMMIT, "");
    w.send(Event::Refresh);
    let buttons: &[&str] = if was_running { &["Relaunch Now", "Not Now"] } else { &["Ok"] };
    let r = w.ask(Popup::new(PopupKind::Worker, "Uninstalled", "Equicord has been uninstalled!", buttons));
    if was_running && r == 0 {
        engine::launch_phoenix(&dir);
    }
    Ok(())
}

/// Returns true if Discord was running (and has now been closed).
fn ask_to_close(w: &Worker, dir: &std::path::Path, why: &str) -> Result<bool, Flow> {
    if engine::phoenix_pids(dir).is_empty() {
        return Ok(false);
    }
    if w.ask(Popup::new(PopupKind::Worker, "Discord Phoenix is open", why, &["Close Discord", "Cancel"])) != 0 {
        return Err(Flow::Cancelled);
    }
    w.step("Closing Discord Phoenix");
    engine::close_phoenix(dir)?;
    Ok(true)
}
