use eframe::egui::{self, Rect};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    Language, OpenIsland, ClickThroughKey, Theme, Autostart, Fullscreen, FullscreenGame,
    ExpandSpeed, HoverSwitchPages, AutoAvoid, IslandLyrics, ExpandedLyrics, LyricsOffset, BrowserAudio,
    #[cfg(feature="sdk-js")] LyricsPicker,
    #[cfg(feature="sdk-js")] IslandLyricStyle,
    #[cfg(feature="sdk-js")] ExpandedLyricStyle,
    FocusTime, BreakTime, Hydration, WaterInterval, ServingSize, WaterGoal, StandUp,
    SittingLimit, AlertHours, PauseAtLunch, LunchTime, SyncTasks, AutoSyncTasks,
    ClipboardHistory, OpenClipboard, TimeIsleShortcut,
    #[cfg(windows)] ShelfApiUrl,
    #[cfg(windows)] ShelfApiModel,
    #[cfg(windows)] ShelfApiKey,
    EnableAlerts, Delivery, VerificationOnly, VerificationHighlight,
    HiddenCodes, HideCodes, CalendarSync, MeetingLead, WeatherSource, WeatherLocation,
    Skin, Blur, IslandShape, IslandSize, Minimal, Mascot, Display, Dock, VerticalPosition,
    HorizontalPosition, TopBar, TopBarPlacement, Temperature, PerformanceResident, PerformanceView,
    WirelessBattery, IslandAlerts,
    #[cfg(windows)] TrayButton,
    #[cfg(windows)] MouseThrough,
    OfficeMode,
    ClockTimeZone, TimeFormat, TimeOfDay, ClockSeconds, ResidentDate, CaptureExclusion,
    SystemStatus, InputLanguage, BluetoothConnections, WeChat, WeCom, Feishu, DingTalk,
    QqApps, NotificationText, SyncMailChanges, MailCheckInterval, AutomaticUpdates, CheckUpdates,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Phase { Find, Scrolled, Animate(f64) }

#[derive(Clone, Copy, Debug)]
pub(crate) struct Focus {
    pub page: usize,
    pub tab: usize,
    pub target: Target,
    pub phase: Phase,
}

#[derive(Clone, Copy)]
struct Row { top: f32, bottom: f32, spacing: f32 }

#[derive(Clone, Copy)]
struct Pass {
    focus: Focus,
    viewport: Rect,
    row: Option<Row>,
    found: bool,
    finished: bool,
}

fn key() -> egui::Id { egui::Id::new("settings-search-focus-pass") }

pub(crate) fn begin(ctx: &egui::Context, focus: Focus, viewport: Rect) {
    ctx.data_mut(|d| d.insert_temp(key(), Pass { focus, viewport, row: None, found: false, finished: false }));
}

pub(crate) fn finish(ctx: &egui::Context) -> Option<Focus> {
    ctx.data_mut(|d| {
        let pass = d.get_temp::<Pass>(key());
        d.remove::<Pass>(key());
        pass
    })
        .filter(|p| p.found && !p.finished)
        .map(|p| p.focus)
}

pub(crate) fn is_active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Pass>(key()).is_some_and(|p| !p.finished))
}

pub(crate) fn row<R>(ui: &mut egui::Ui, target: Target, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    row_for(ui, &[target], draw)
}

pub(crate) fn row_for<R>(ui: &mut egui::Ui, targets: &[Target], draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let track = ui.data(|d| d.get_temp::<Pass>(key())
        .is_some_and(|p| !p.finished && !p.found && targets.contains(&p.focus.target)));
    if !track { return draw(ui); }
    let top = ui.cursor().top();
    let value = draw(ui);
    let bottom = ui.min_rect().bottom();
    if bottom > top {
        let row = Row { top, bottom, spacing: ui.spacing().item_spacing.y };
        ui.data_mut(|d| {
            if let Some(mut p) = d.get_temp::<Pass>(key()) {
                p.row = Some(row);
                d.insert_temp(key(), p);
            }
        });
    }
    value
}

pub(crate) fn card(
    ui: &egui::Ui, frame: egui::Frame, slot: egui::layers::ShapeIdx,
) {
    let Some(mut pass) = ui.data(|d| d.get_temp::<Pass>(key())) else { return; };
    let Some(row) = pass.row.take() else { return; };
    let content = ui.min_rect();
    if row.top < content.top() || row.bottom > content.bottom() { return; }
    pass.found = true;

    let plate = measure_plate(ui, frame, slot, row);
    let target = plate.rect;
    let in_view = pass.viewport.top() <= target.top() && target.bottom() <= pass.viewport.bottom();
    let now = ui.input(|i| i.time);
    match pass.focus.phase {
        Phase::Find if !in_view => {
            // Center the whole background, including the card edge and nearby separators.
            let margin = ((pass.viewport.height() - target.height()) * 0.5).clamp(0.0, 8.0);
            ui.scroll_to_rect_animation(
                target.expand2(egui::vec2(0.0, margin)), Some(egui::Align::Center), egui::style::ScrollAnimation::none(),
            );
            pass.focus.phase = Phase::Scrolled;
            ui.ctx().request_repaint();
        }
        Phase::Scrolled if !in_view && !(target.height() > pass.viewport.height() && pass.viewport.intersects(target)) => {
            pass.finished = true;
        }
        Phase::Find | Phase::Scrolled => {
            pass.focus.phase = Phase::Animate(now);
            ui.ctx().request_repaint();
        }
        Phase::Animate(start) => {
            let elapsed = now - start;
            let opacity = highlight_opacity(elapsed);
            if elapsed >= END || !pass.viewport.intersects(target) {
                pass.finished = true;
            } else {
                if opacity > 0.0 { paint(ui, slot, plate, opacity); }
                if (ENTER..HOLD_END).contains(&elapsed) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(HOLD_END - elapsed));
                } else {
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(key(), pass));
}

const ENTER: f64 = 0.120;
const HOLD_END: f64 = ENTER + 0.450;
const END: f64 = HOLD_END + 1.0;

fn highlight_opacity(elapsed: f64) -> f32 {
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    if elapsed < ENTER {
        smooth((elapsed / ENTER).clamp(0.0, 1.0)) as f32
    } else if elapsed < HOLD_END {
        1.0
    } else {
        (1.0 - smooth((elapsed - HOLD_END).clamp(0.0, 1.0))) as f32
    }
}

struct Plate {
    rect: Rect,
    radius: egui::CornerRadius,
    dividers: [Option<usize>; 2],
}

fn measure_plate(ui: &egui::Ui, frame: egui::Frame, slot: egui::layers::ShapeIdx, row: Row) -> Plate {
    let content = ui.min_rect();
    let card = frame.fill_rect(content);
    let is_first = row.top <= content.top() + 0.5;
    let is_last = row.bottom >= content.bottom() - 0.5;
    let mut top = if is_first { card.top() } else { row.top - row.spacing / 2.0 };
    let mut bottom = if is_last { card.bottom() } else { row.bottom + row.spacing / 2.0 };
    // Find the two adjacent full-width separators in this card, not text/slider strokes.
    let layer = ui.layer_id();
    let dividers = ui.ctx().graphics_mut(|graphics| {
        let list = graphics.get_mut(layer).unwrap();
        let mut before = None;
        let mut after = None;
        for idx in slot.0 + 1..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(idx), |entry| {
                let egui::Shape::LineSegment { points: [a,b], stroke } = &entry.shape else { return; };
                if (a.y - b.y).abs() > 0.01 || (a.x - b.x).abs() < content.width() - 2.0 { return; }
                let y = a.y;
                let edge = stroke.width / 2.0;
                if y <= row.top + 0.5 && y >= row.top - row.spacing - 5.0 {
                    before = Some((idx, y - edge));
                }
                if after.is_none() && y >= row.bottom - 0.5 && y <= row.bottom + row.spacing + 5.0 {
                    after = Some((idx, y + edge));
                }
            });
        }
        if let Some((_, y)) = before { top = top.min(y); }
        if let Some((_, y)) = after { bottom = bottom.max(y); }
        [before.map(|(idx, _)| idx), after.map(|(idx, _)| idx)]
    });
    let rect = Rect::from_min_max(egui::pos2(card.left(), top.max(card.top())), egui::pos2(card.right(), bottom.min(card.bottom())));
    let corners = frame.corner_radius;
    let radius = egui::CornerRadius {
        nw: if is_first { corners.nw } else { 0 }, ne: if is_first { corners.ne } else { 0 },
        sw: if is_last { corners.sw } else { 0 }, se: if is_last { corners.se } else { 0 },
    };
    Plate { rect, radius, dividers }
}

fn paint(ui: &egui::Ui, slot: egui::layers::ShapeIdx, plate: Plate, opacity: f32) {
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.get_mut(layer).unwrap();
        for idx in plate.dividers.into_iter().flatten() {
            list.mutate_shape(egui::layers::ShapeIdx(idx), |entry| {
                if let egui::Shape::LineSegment { stroke, .. } = &mut entry.shape {
                    stroke.color = stroke.color.gamma_multiply(1.0 - opacity);
                }
            });
        }
    });
    let color = crate::extras::settings_sidebar_selected_color(ui.ctx()).gamma_multiply(opacity);
    ui.painter().set(slot, egui::epaint::RectShape::filled(plate.rect, plate.radius, color));
}
