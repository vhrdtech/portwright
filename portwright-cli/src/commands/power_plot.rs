//! `portwright power plot` (CLI-56): VBUS, current and power as live charts in the terminal, each axis fitted to
//! the window's data in the unit that suits it (µA, mA or A). The window, statistics and axes are
//! `portwright_core::meter_trace`; this module draws them and reads the keys.

use std::io::IsTerminal;
use std::time::{Duration, Instant};

use portwright_core::Dongle;
use portwright_core::api::{MeterReading, Second};
use portwright_core::client::observe::{BatchedOwned, ObserveEvent, Observed, PowerMeterUpdate};
use portwright_core::meter_trace::{self, MeterTrace, Point, Quantity};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Axis, Block, Chart, Dataset, GraphType, Paragraph};

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::theme::Theme;

/// How often the screen is redrawn and the keys are read.
const FRAME_INTERVAL: Duration = Duration::from_millis(50);
/// The shortest window `+` zooms to.
pub(super) const WINDOW_MIN: Duration = Duration::from_secs(1);
/// The longest window `-` zooms to.
pub(super) const WINDOW_MAX: Duration = Duration::from_secs(3600);
/// Most y-axis ticks of one chart.
const TICKS_MAX: usize = 6;

/// What the meter is asked for: `power watch` and `power plot` share it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Source {
    /// A reading every interval.
    Every(Duration),
    /// A reading when it moves beyond the deadband, debounced.
    OnChange(Duration),
    /// Every ADC sequence, in batches at most this old.
    Samples(Duration),
}

impl Source {
    /// The source the `--interval`, `--on-change` and `--samples` flags ask for.
    pub(crate) const fn new(interval: Duration, on_change: bool, samples: bool) -> Self {
        if samples {
            Self::Samples(interval)
        } else if on_change {
            Self::OnChange(interval)
        } else {
            Self::Every(interval)
        }
    }
}

/// `power plot`: refuse anything but a terminal, open the dongle, then draw until `q`.
pub(super) fn run(ctx: &Context, source: Source, window: Duration) -> anyhow::Result<ExitCode> {
    if !matches!(ctx.format, Format::Text) {
        anyhow::bail!("`power plot` draws charts: for data, use `power watch --format jsonl`");
    }
    if !std::io::stdout().is_terminal() {
        anyhow::bail!(
            "`power plot` needs a terminal on stdout: for a pipe or a file, use `power watch --format jsonl`"
        );
    }
    let colour = Theme::for_stdout(ctx.color);
    let palette = Palette::new(colour.colour(), colour.truecolor());
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = Dongle::open(selector.as_ref()).await?;
        let mut observer = super::power::observe_meter(&dongle, source).await?;
        let mut plot = Plot::new(source, window, palette);
        let result = {
            let mut terminal = ratatui::try_init()?;
            let _restore = RestoreOnDrop;
            let started = Instant::now();
            let mut frames = tokio::time::interval(FRAME_INTERVAL);
            frames.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut dirty = true;
            loop {
                tokio::select! {
                    event = observer.recv_event() => match event {
                        Ok(ObserveEvent::Update(u)) => {
                            plot.on_update(u, started.elapsed());
                            dirty = true;
                        }
                        Ok(ObserveEvent::Disconnected) => { plot.link_up = false; dirty = true; }
                        Ok(ObserveEvent::Resumed) => { plot.link_up = true; dirty = true; }
                        Ok(ObserveEvent::Dropped { events }) => { plot.dropped += events; dirty = true; }
                        Ok(ObserveEvent::Ended) => {
                            break Err(anyhow::anyhow!("the device ended the observation"));
                        }
                        Err(e) => break Err(e.into()),
                    },
                    _ = frames.tick() => {
                        let mut quit = false;
                        while event::poll(Duration::ZERO)? {
                            match event::read()? {
                                Event::Key(key) => {
                                    quit |= plot.on_key(key);
                                    dirty = true;
                                }
                                Event::Resize(..) => dirty = true,
                                _ => {}
                            }
                        }
                        if quit {
                            break Ok(());
                        }
                        if dirty {
                            terminal.draw(|frame| plot.draw(frame))?;
                            dirty = false;
                        }
                    }
                }
            }
        };
        dongle.close().await?;
        result
    })?;
    Ok(ExitCode::Success)
}

/// Gives the terminal back (main screen, cooked mode) however the plot ends.
struct RestoreOnDrop;

impl Drop for RestoreOnDrop {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

/// The colour of each chart, or none at all with `--color never` / `NO_COLOR`.
#[derive(Debug, Clone, Copy)]
struct Palette {
    voltage: Style,
    current: Style,
    power: Style,
    dim: Style,
    warn: Style,
}

impl Palette {
    fn new(colour: bool, truecolor: bool) -> Self {
        let fg = |rgb: (u8, u8, u8), ansi: Color| {
            if !colour {
                Style::new()
            } else if truecolor {
                Style::new().fg(Color::Rgb(rgb.0, rgb.1, rgb.2))
            } else {
                Style::new().fg(ansi)
            }
        };
        Self {
            voltage: fg((0xFF, 0xD8, 0x66), Color::LightYellow),
            current: fg((0x5E, 0xE6, 0xC0), Color::LightCyan),
            power: fg((0x9C, 0x8C, 0xFF), Color::LightMagenta),
            dim: if colour {
                Style::new().add_modifier(Modifier::DIM)
            } else {
                Style::new()
            },
            warn: fg((0xFF, 0x61, 0x88), Color::LightRed),
        }
    }

    const fn of(&self, quantity: Quantity) -> Style {
        match quantity {
            Quantity::Voltage => self.voltage,
            Quantity::Current => self.current,
            Quantity::Power => self.power,
        }
    }
}

/// The plot's state: the trace and what the header line says.
struct Plot {
    trace: MeterTrace,
    source: Source,
    palette: Palette,
    paused: bool,
    link_up: bool,
    missed: u64,
    dropped: u64,
    malformed: u64,
}

impl Plot {
    fn new(source: Source, window: Duration, palette: Palette) -> Self {
        Self {
            trace: MeterTrace::new(window),
            source,
            palette,
            paused: false,
            link_up: true,
            missed: 0,
            dropped: 0,
            malformed: 0,
        }
    }

    /// Add the readings of one update: samples at their device time, a single reading at `elapsed`.
    fn on_update(&mut self, u: Observed<PowerMeterUpdate>, elapsed: Duration) {
        self.missed += u64::from(u.missed);
        match u.value.reading {
            Some(BatchedOwned::Samples(series)) => {
                match BatchedOwned::Samples(series).into_samples(u.t, u.sample_times.as_deref()) {
                    Ok(rows) => {
                        for (reading, t) in rows {
                            match t.as_ref().map(Second::to_f64) {
                                Some(t_s) => self.on_reading(t_s, &reading),
                                None => self.malformed += 1,
                            }
                        }
                    }
                    Err(_) => self.malformed += 1,
                }
            }
            Some(BatchedOwned::One(reading)) => self.on_reading(elapsed.as_secs_f64(), &reading),
            None => {}
        }
    }

    fn on_reading(&mut self, t_s: f64, reading: &MeterReading) {
        if !self.paused {
            self.trace.push(Point::new(t_s, reading));
        }
    }

    /// Act on a key; true to quit.
    fn on_key(&mut self, key: KeyEvent) -> bool {
        if key.kind != KeyEventKind::Press {
            return false;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
            KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Char('+' | '=') => {
                let w = (self.trace.window() / 2).max(WINDOW_MIN);
                self.trace.set_window(w);
            }
            KeyCode::Char('-') => {
                let w = (self.trace.window() * 2).min(WINDOW_MAX);
                self.trace.set_window(w);
            }
            _ => {}
        }
        false
    }

    fn draw(&self, frame: &mut Frame) {
        let [header, voltage, current, power] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Fill(1),
            Constraint::Fill(1),
        ])
        .areas(frame.area());
        frame.render_widget(Paragraph::new(self.header_line()), header);
        self.draw_chart(frame, Quantity::Voltage, voltage, false);
        self.draw_chart(frame, Quantity::Current, current, false);
        self.draw_chart(frame, Quantity::Power, power, true);
    }

    fn header_line(&self) -> Line<'_> {
        let dim = self.palette.dim;
        let source = match self.source {
            Source::Every(i) => format!("every {}", humantime::format_duration(i)),
            Source::OnChange(i) => format!("on change, {}", humantime::format_duration(i)),
            Source::Samples(_) => "every sample".to_owned(),
        };
        let mut spans = vec![
            Span::styled("power plot", Style::new().add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {source}"), dim),
            Span::styled(
                format!(
                    "  window {}",
                    humantime::format_duration(self.trace.window())
                ),
                dim,
            ),
            Span::styled(format!("  {} points", self.trace.points().len()), dim),
        ];
        if self.paused {
            spans.push(Span::styled("  paused", self.palette.warn));
        }
        if !self.link_up {
            spans.push(Span::styled("  link down", self.palette.warn));
        }
        for (count, what) in [
            (self.missed, "missed"),
            (self.dropped, "dropped"),
            (self.malformed, "malformed"),
        ] {
            if count > 0 {
                spans.push(Span::styled(format!("  {count} {what}"), self.palette.warn));
            }
        }
        spans.push(Span::styled("   space pause  +/- zoom  q quit", dim));
        Line::from(spans)
    }

    fn draw_chart(&self, frame: &mut Frame, quantity: Quantity, area: Rect, x_labels: bool) {
        let style = self.palette.of(quantity);
        let stats = self.trace.stats(quantity);
        let unit = quantity.unit();
        let mut title = vec![Span::styled(
            format!(" {} ", quantity.name()),
            style.add_modifier(Modifier::BOLD),
        )];
        match stats {
            Some(s) => {
                title.push(Span::styled(
                    meter_trace::format_value(s.last, unit),
                    Style::new().add_modifier(Modifier::BOLD),
                ));
                title.push(Span::styled(
                    format!(
                        "  min {}  max {}  avg {} ",
                        meter_trace::format_value(s.min, unit),
                        meter_trace::format_value(s.max, unit),
                        meter_trace::format_value(s.mean, unit),
                    ),
                    self.palette.dim,
                ));
            }
            None => title.push(Span::styled("waiting for readings ", self.palette.dim)),
        }

        // Less the borders and, on the bottom chart, the x axis and its labels.
        let rows = usize::from(area.height.saturating_sub(if x_labels { 4 } else { 2 }));
        let (min, max) = stats.map_or((0.0, 0.0), |s| (s.min, s.max));
        let axis = fit_axis(quantity, min, max, rows);
        let y_labels = y_labels(&axis, rows);
        let label_width = y_labels.iter().map(String::len).max().unwrap_or(0);
        let columns = usize::from(area.width.saturating_sub(4)).saturating_sub(label_width);
        let data = self.trace.envelope(quantity, columns * 2);

        let window_s = self.trace.window().as_secs_f64();
        let x_axis = Axis::default()
            .bounds([-window_s, 0.0])
            .style(self.palette.dim);
        let x_axis = if x_labels {
            let half = self.trace.window() / 2;
            x_axis.labels([
                format!("-{}", humantime::format_duration(self.trace.window())),
                format!("-{}", humantime::format_duration(half)),
                "now".to_owned(),
            ])
        } else {
            x_axis
        };
        let y_axis = Axis::default()
            .bounds([axis.lo, axis.hi])
            .labels(y_labels)
            .style(self.palette.dim);
        let chart = Chart::new(vec![
            Dataset::default()
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(style)
                .data(&data),
        ])
        .block(
            Block::bordered()
                .title(Line::from(title))
                .border_style(self.palette.dim),
        )
        .x_axis(x_axis)
        .y_axis(y_axis);
        frame.render_widget(chart, area);
    }
}

/// The axis of `quantity` from `min` to `max` with a tick every second row or so, never more ticks than `rows`
/// ([meter_trace::Axis::fit] may round to more ticks than asked).
fn fit_axis(quantity: Quantity, min: f64, max: f64, rows: usize) -> meter_trace::Axis {
    let mut ticks = (rows / 2).clamp(2, TICKS_MAX);
    loop {
        let axis = meter_trace::Axis::fit(quantity, min, max, ticks);
        if axis.ticks().len() <= rows || ticks == 2 {
            return axis;
        }
        ticks -= 1;
    }
}

/// The y labels for `rows` rows of plot, with the unit, one per row from the bottom: each tick's label on the row nearest its
/// value, the other rows blank. ratatui puts label `i` of `n` on row `i * (rows - 1) / (n - 1)` rounded down, so
/// a label per tick would drift off its value whenever the tick count doesn't divide the height.
fn y_labels(axis: &meter_trace::Axis, rows: usize) -> Vec<String> {
    let rows = rows.max(2);
    let mut labels = vec![String::new(); rows];
    let span = axis.hi - axis.lo;
    for tick in axis.ticks() {
        #[expect(clippy::cast_precision_loss, reason = "a terminal's height")]
        let position = (tick - axis.lo) / span * (rows - 1) as f64;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "ticks lie from lo to hi, so the row is in 0..rows"
        )]
        let row = position.round().clamp(0.0, (rows - 1) as f64) as usize;
        if let Some(slot) = labels.get_mut(row) {
            *slot = format!("{} {}", axis.label(tick), axis.unit_label());
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::api::{Ampere, Volt};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn reading(mv: i32, ma: i32) -> MeterReading {
        MeterReading {
            vbus_in: Volt::milli(mv),
            current: Ampere::milli(ma),
        }
    }

    fn screen(plot: &Plot, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| plot.draw(f)).unwrap();
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn plain_plot(window_s: u64) -> Plot {
        Plot::new(
            Source::Every(Duration::from_millis(200)),
            Duration::from_secs(window_s),
            Palette::new(false, false),
        )
    }

    #[test]
    fn a_standby_draw_in_milliamps() {
        let mut plot = plain_plot(10);
        for i in 0..50 {
            // 5 V, 15-17 mA, a step up halfway.
            let ma = if i < 25 { 15 } else { 17 };
            plot.on_reading(f64::from(i) * 0.2, &reading(5_010 + i % 3, ma));
        }
        insta::assert_snapshot!(screen(&plot, 100, 30));
    }

    #[test]
    fn a_load_in_amps_and_the_header_flags() {
        let mut plot = plain_plot(4);
        for i in 0..40 {
            plot.on_reading(f64::from(i) * 0.1, &reading(4_900, 100 + i * 45));
        }
        plot.paused = true;
        plot.link_up = false;
        plot.missed = 3;
        let s = screen(&plot, 100, 24);
        assert!(s.contains(" Current 1.855 A"), "{s}");
        assert!(
            s.contains("paused") && s.contains("link down") && s.contains("3 missed"),
            "{s}"
        );
        // Paused: readings stop going in.
        plot.on_reading(4.0, &reading(4_900, 5_000));
        assert_eq!(plot.trace.points().len(), 40);
    }

    #[test]
    fn empty_and_tiny_terminals_draw() {
        let plot = plain_plot(30);
        let s = screen(&plot, 100, 24);
        assert!(s.contains("waiting for readings"), "{s}");
        screen(&plot, 10, 4);
    }

    #[test]
    fn every_tick_sits_on_its_own_row() {
        assert_eq!(
            y_labels(&fit_axis(Quantity::Voltage, 4.963, 5.002, 1), 1).len(),
            2
        );
        for rows in 3..40 {
            let axis = fit_axis(Quantity::Voltage, 4.963, 5.002, rows);
            let labels = y_labels(&axis, rows);
            assert_eq!(labels.len(), rows);
            let shown = labels.iter().filter(|l| !l.is_empty()).count();
            assert_eq!(shown, axis.ticks().len(), "{rows} rows: {labels:?}");
            assert_eq!(
                labels[0],
                format!("{} V", axis.label(axis.lo)),
                "the bottom row is lo"
            );
            assert_eq!(
                labels[rows - 1],
                format!("{} V", axis.label(axis.hi)),
                "the top row is hi"
            );
        }
    }

    #[test]
    fn keys_zoom_pause_and_quit() {
        let mut plot = plain_plot(30);
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert!(!plot.on_key(key('+')));
        assert_eq!(plot.trace.window(), Duration::from_secs(15));
        for _ in 0..20 {
            plot.on_key(key('-'));
        }
        assert_eq!(plot.trace.window(), WINDOW_MAX);
        for _ in 0..30 {
            plot.on_key(key('+'));
        }
        assert_eq!(plot.trace.window(), WINDOW_MIN);
        plot.on_key(key(' '));
        assert!(plot.paused);
        assert!(plot.on_key(key('q')));
        assert!(plot.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_samples_go_in_at_their_device_time() {
        let mock = portwright_core::mock::MockDevice::start("cli/power_plot_samples");
        let dongle = mock.open().await.unwrap();
        let mut observer = crate::commands::power::observe_meter(
            &dongle,
            Source::Samples(Duration::from_millis(20)),
        )
        .await
        .unwrap();
        let mut plot = plain_plot(30);
        tokio::time::timeout(Duration::from_secs(5), async {
            while plot.trace.points().len() < 20 {
                if let ObserveEvent::Update(u) = observer.recv_event().await.unwrap() {
                    // A host time far from the device's: samples must not use it.
                    plot.on_update(u, Duration::from_secs(1_000));
                }
            }
        })
        .await
        .expect("20 samples within 5 s");
        assert_eq!(plot.malformed, 0);
        let times: Vec<f64> = plot.trace.points().map(|p| p.t_s).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
        assert!(
            times.iter().all(|t| *t < 1_000.0),
            "device times: {times:?}"
        );
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_readings_reach_the_plot() {
        let mock = portwright_core::mock::MockDevice::start("cli/power_plot");
        let dongle = mock.open().await.unwrap();
        let interval = Duration::from_millis(20);
        let mut observer = crate::commands::power::observe_meter(&dongle, Source::Every(interval))
            .await
            .unwrap();
        let mut plot = plain_plot(30);
        for i in 0..3u32 {
            let event = tokio::time::timeout(Duration::from_secs(5), observer.recv_event())
                .await
                .expect("an update within 5 s")
                .unwrap();
            if let ObserveEvent::Update(u) = event {
                plot.on_update(u, Duration::from_millis(u64::from(i) * 20));
            }
        }
        assert!(plot.trace.points().len() >= 1, "readings went in");
        let s = screen(&plot, 100, 24);
        assert!(!s.contains("waiting for readings"), "{s}");
        dongle.close().await.unwrap();
    }
}
