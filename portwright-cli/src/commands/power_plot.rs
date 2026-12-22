//! `portwright power plot` (CLI-56): VBUS, current and power as live charts in the terminal, each axis fitted to
//! the window's data in the unit that suits it (µA, mA or A). The window, statistics and axes are
//! `portwright_core::meter_trace`; this module draws them and reads the keys.

use std::io::Write as _;
use std::time::{Duration, Instant};

use portwright_core::Dongle;
use portwright_core::api::{MeterReading, Second};
use portwright_core::client::observe::{
    BatchedOwned, ObserveEvent, Observed, Observer, PowerMeterUpdate,
};
use portwright_core::meter_trace::{self, ClockMap, MeterTrace, Point, Quantity};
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
pub(super) const WINDOW_MIN: Duration = Duration::from_millis(100);
/// The longest window `-` zooms to.
pub(super) const WINDOW_MAX: Duration = Duration::from_secs(3600);
/// Most y-axis ticks of one chart.
const TICKS_MAX: usize = 6;
/// The reading intervals `s` and `S` step through, slowest first; those shorter than the device's meter window
/// are left out, as they would only repeat a reading.
const SPEEDS: [Duration; 10] = [
    Duration::from_secs(1),
    Duration::from_millis(500),
    Duration::from_millis(200),
    Duration::from_millis(100),
    Duration::from_millis(50),
    Duration::from_millis(20),
    Duration::from_millis(10),
    Duration::from_millis(5),
    Duration::from_millis(2),
    Duration::from_millis(1),
];
/// About one ADC sequence of the meter: the time per reading of every sample, for scaling the window.
const SAMPLE_PERIOD: Duration = Duration::from_micros(625);
/// How old a batch of samples may get once `s` reaches every sample: about a frame.
const SAMPLES_BATCH_AGE: Duration = Duration::from_millis(50);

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
    /// About how long one reading of this source takes.
    pub(crate) const fn period(self) -> Duration {
        match self {
            Self::Every(i) | Self::OnChange(i) => i,
            Self::Samples(_) => SAMPLE_PERIOD,
        }
    }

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
    if !ctx.host.stdout.is_terminal() {
        anyhow::bail!(
            "`power plot` needs a terminal on stdout: for a pipe or a file, use `power watch --format jsonl`"
        );
    }
    let colour = Theme::for_sink(ctx.color, &ctx.host.stdout);
    let palette = Palette::new(colour.colour(), colour.truecolor());
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut observer = super::power::observe_meter(&dongle, source).await?;
        let meter_window = super::optional(dongle.device().settings().meter_window().await)?;
        let mut plot = Plot::new(source, window, palette, Instant::now());
        plot.speeds = Speeds::new(meter_window.map(|w| w.to_f64()));
        if matches!(source, Source::Samples(_)) {
            plot.speeds.samples = Some(true);
        }
        if let Some(screen) = ctx.host.stdout.tap_terminal() {
            let result = record(ctx, &mut plot, &mut observer, screen, colour.colour()).await;
            dongle.close().await?;
            return result;
        }
        let result = {
            let mut terminal = ratatui::try_init()?;
            let _restore = RestoreOnDrop;
            let mut frames = tokio::time::interval(FRAME_INTERVAL);
            frames.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    event = observer.recv_event() => match event {
                        Ok(ObserveEvent::Update(u)) => plot.on_update(u),
                        Ok(ObserveEvent::Disconnected) => plot.link_up = false,
                        Ok(ObserveEvent::Resumed) => plot.link_up = true,
                        Ok(ObserveEvent::Dropped { events }) => plot.dropped += events,
                        Ok(ObserveEvent::Ended) => {
                            break Err(anyhow::anyhow!("the device ended the observation"));
                        }
                        Err(e) => break Err(e.into()),
                    },
                    _ = frames.tick() => {
                        let mut quit = false;
                        while event::poll(Duration::ZERO)? {
                            if let Event::Key(key) = event::read()? {
                                quit |= plot.on_key(key);
                            }
                        }
                        if quit {
                            break Ok(());
                        }
                        if let Err(e) = switch_source(&mut plot, &dongle, &mut observer).await {
                            break Err(e);
                        }
                        // Every frame: the time axis follows the clock, not the readings.
                        plot.tick(Instant::now());
                        terminal.draw(|frame| plot.draw(frame))?;
                    }
                }
            }
        };
        dongle.close().await?;
        result
    })?;
    Ok(ExitCode::Success)
}

/// `power plot` on a terminal a test's tap stands for (PKG-16), for a book recording: one frame per update into
/// the tap, at the dongle's pace and on its clock, until `screen.view_for` of readings went by; then the view quits
/// as on `q` and hands its last screen to the tap as text. A real terminal gets the same bytes: the alternate
/// screen, the frames as ratatui draws them, and the main screen back.
async fn record(
    ctx: &Context,
    plot: &mut Plot,
    observer: &mut Observer<PowerMeterUpdate>,
    screen: crate::host::TapTerminal,
    colour: bool,
) -> anyhow::Result<()> {
    use ratatui::backend::CrosstermBackend;
    use ratatui::crossterm::cursor::Show;
    use ratatui::crossterm::queue;
    use ratatui::crossterm::style::Colored;
    use ratatui::crossterm::terminal::{
        Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
    };
    use ratatui::{Terminal, TerminalOptions, Viewport};

    // crossterm drops colours when this process has NO_COLOR: the recording follows the theme alone
    Colored::set_ansi_color_disabled(!colour);

    // the alternate screen, cleared, as `ratatui::init` asks for
    let mut enter = Vec::new();
    queue!(enter, EnterAlternateScreen, Clear(ClearType::All))?;
    ctx.host.stdout.writer().write_all(&enter)?;
    let area = Rect::new(0, 0, screen.columns, screen.rows);
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(ctx.host.stdout.writer()),
        TerminalOptions {
            viewport: Viewport::Fixed(area),
        },
    )?;
    let mut first_s = None;
    loop {
        match observer.recv_event().await? {
            ObserveEvent::Update(mut u) => {
                // the dongle's clock is the host's: the recording plays at the scene's pace
                let Some(t_s) = u.t.as_ref().map(Second::to_f64) else {
                    continue;
                };
                let since = Duration::from_secs_f64((t_s - *first_s.get_or_insert(t_s)).max(0.0));
                u.received = plot.started + since;
                plot.on_update(u);
                plot.tick(plot.started + since);
                terminal.draw(|frame| plot.draw(frame))?;
                if since >= screen.view_for {
                    break;
                }
            }
            ObserveEvent::Disconnected => plot.link_up = false,
            ObserveEvent::Resumed => plot.link_up = true,
            ObserveEvent::Dropped { events } => plot.dropped += events,
            ObserveEvent::Ended => anyhow::bail!("the device ended the observation"),
        }
    }
    ctx.host
        .stdout
        .last_screen(&screen_text(plot, screen.columns, screen.rows));
    // the cursor and the main screen back, as `ratatui::restore` does
    let mut leave = Vec::new();
    queue!(leave, Show, LeaveAlternateScreen)?;
    ctx.host.stdout.writer().write_all(&leave)?;
    Ok(())
}

/// What `plot` draws on a terminal of `columns` by `rows`, as plain text: each line without its trailing spaces.
fn screen_text(plot: &Plot, columns: u16, rows: u16) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(columns, rows))
        .expect("a test backend always draws");
    terminal
        .draw(|frame| plot.draw(frame))
        .expect("a test backend always draws");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        let mut line = String::new();
        for x in 0..buffer.area.width {
            line.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// Subscribe to the source a key asked for, if any, in place of `observer`. Every sample on a firmware without
/// them is noted and skipped from then on; any other failure ends the plot.
async fn switch_source(
    plot: &mut Plot,
    dongle: &Dongle,
    observer: &mut Observer<PowerMeterUpdate>,
) -> anyhow::Result<()> {
    let Some(wanted) = plot.wanted.take() else {
        return Ok(());
    };
    match super::power::observe_meter(dongle, wanted).await {
        Ok(new) => {
            *observer = new;
            // The window follows the rate, so the screen holds about as many readings as before.
            let ratio = wanted.period().as_secs_f64() / plot.source.period().as_secs_f64();
            let window = Duration::from_secs_f64(plot.trace.window().as_secs_f64() * ratio);
            plot.trace.set_window(window.clamp(WINDOW_MIN, WINDOW_MAX));
            plot.source = wanted;
            plot.note = None;
            if matches!(wanted, Source::Samples(_)) {
                plot.speeds.samples = Some(true);
            }
            Ok(())
        }
        Err(e) if e.is_unimplemented() && matches!(wanted, Source::Samples(_)) => {
            plot.speeds.samples = Some(false);
            plot.note = Some("no every-sample: firmware lacks meter-samples".to_owned());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// The reading rates the dongle can give: intervals down to its meter window, then every sample where the
/// firmware has them.
#[derive(Debug, Clone)]
struct Speeds {
    /// Intervals from [SPEEDS] no shorter than the meter window, slowest first; never empty.
    every: Vec<Duration>,
    /// Every sample: `None` until tried, then whether the firmware has them.
    samples: Option<bool>,
}

impl Speeds {
    /// The rates for a meter window of `window_s` seconds (all of [SPEEDS] when unknown).
    fn new(window_s: Option<f64>) -> Self {
        let every: Vec<Duration> = SPEEDS
            .iter()
            .copied()
            .filter(|d| window_s.is_none_or(|w| d.as_secs_f64() >= w - 1e-9))
            .collect();
        let every = if every.is_empty() {
            vec![SPEEDS[0]]
        } else {
            every
        };
        Self {
            every,
            samples: None,
        }
    }

    fn slowest(&self) -> Duration {
        self.every.first().copied().unwrap_or(SPEEDS[0])
    }

    fn fastest(&self) -> Duration {
        self.every.last().copied().unwrap_or(SPEEDS[0])
    }

    /// The next faster rate after `source`: every sample after the fastest interval (unless the firmware has
    /// none), back to the slowest after that.
    fn faster(&self, source: Source) -> Source {
        match source {
            Source::Every(i) | Source::OnChange(i) => match self.every.iter().find(|d| **d < i) {
                Some(d) => Source::Every(*d),
                None if self.samples != Some(false) => Source::Samples(SAMPLES_BATCH_AGE),
                None => Source::Every(self.slowest()),
            },
            Source::Samples(_) => Source::Every(self.slowest()),
        }
    }

    /// The next slower rate before `source`, wrapping from the slowest to the fastest.
    fn slower(&self, source: Source) -> Source {
        match source {
            Source::Every(i) | Source::OnChange(i) => {
                match self.every.iter().rev().find(|d| **d > i) {
                    Some(d) => Source::Every(*d),
                    None if self.samples != Some(false) => Source::Samples(SAMPLES_BATCH_AGE),
                    None => Source::Every(self.fastest()),
                }
            }
            Source::Samples(_) => Source::Every(self.fastest()),
        }
    }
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

/// The plot's state: the trace and what the header line says. Times are host seconds since `started`; readings
/// the device stamped are put on that clock by `clock`.
struct Plot {
    trace: MeterTrace,
    clock: ClockMap,
    started: Instant,
    /// The right edge of the charts, host seconds; held while paused.
    now_s: f64,
    source: Source,
    palette: Palette,
    show_voltage: bool,
    paused: bool,
    link_up: bool,
    missed: u64,
    dropped: u64,
    malformed: u64,
    /// What `s` and `S` step through.
    speeds: Speeds,
    /// The source a key asked for, until the loop subscribes to it.
    wanted: Option<Source>,
    /// Why the last step didn't happen.
    note: Option<String>,
}

impl Plot {
    fn new(source: Source, window: Duration, palette: Palette, started: Instant) -> Self {
        Self {
            trace: MeterTrace::new(window),
            clock: ClockMap::new(),
            started,
            now_s: 0.0,
            source,
            palette,
            show_voltage: false,
            paused: false,
            link_up: true,
            missed: 0,
            dropped: 0,
            malformed: 0,
            speeds: Speeds::new(None),
            wanted: None,
            note: None,
        }
    }

    /// Add the readings of one update at their device time put on the host's clock, or at its arrival when the
    /// device didn't stamp it.
    fn on_update(&mut self, u: Observed<PowerMeterUpdate>) {
        self.missed += u64::from(u.missed);
        let received_s = u
            .received
            .saturating_duration_since(self.started)
            .as_secs_f64();
        match u.value.reading {
            Some(BatchedOwned::Samples(series)) => {
                let Ok(rows) =
                    BatchedOwned::Samples(series).into_samples(u.t, u.sample_times.as_deref())
                else {
                    self.malformed += 1;
                    return;
                };
                let rows: Vec<_> = rows
                    .into_iter()
                    .filter_map(|(r, t)| match t.as_ref().map(Second::to_f64) {
                        Some(t_s) => Some((t_s, r)),
                        None => {
                            self.malformed += 1;
                            None
                        }
                    })
                    .collect();
                if let Some(newest) = rows.iter().map(|(t, _)| *t).reduce(f64::max) {
                    self.clock.observe(newest, received_s);
                }
                for (t_s, reading) in rows {
                    let host_s = self.clock.to_host(t_s).unwrap_or(received_s);
                    self.on_reading(host_s, &reading);
                }
            }
            Some(BatchedOwned::One(reading)) => {
                let host_s = match u.t.as_ref().map(Second::to_f64) {
                    Some(t_s) => {
                        self.clock.observe(t_s, received_s);
                        self.clock.to_host(t_s).unwrap_or(received_s)
                    }
                    None => received_s,
                };
                self.on_reading(host_s, &reading);
            }
            None => {}
        }
    }

    /// Move the charts' right edge to `now`, unless paused.
    fn tick(&mut self, now: Instant) {
        if !self.paused {
            self.now_s = now.saturating_duration_since(self.started).as_secs_f64();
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
            KeyCode::Char('v' | 'V') => self.show_voltage = !self.show_voltage,
            KeyCode::Char('s') => self.wanted = Some(self.speeds.faster(self.source)),
            KeyCode::Char('S') => self.wanted = Some(self.speeds.slower(self.source)),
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
        let charts: &[Quantity] = if self.show_voltage {
            &Quantity::ALL
        } else {
            &[Quantity::Current, Quantity::Power]
        };
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        frame.render_widget(Paragraph::new(self.header_line()), header);
        frame.render_widget(Paragraph::new(self.footer_line()), footer);
        let areas = Layout::vertical(charts.iter().map(|_| Constraint::Fill(1))).split(body);
        let fitted: Vec<_> = charts
            .iter()
            .zip(areas.iter())
            .enumerate()
            .map(|(i, (quantity, area))| {
                let x_labels = i + 1 == charts.len();
                // Less the borders and, on the bottom chart, the x axis and its labels.
                let rows = usize::from(area.height.saturating_sub(if x_labels { 4 } else { 2 }));
                let (min, max) = self
                    .trace
                    .stats(*quantity)
                    .map_or((0.0, 0.0), |s| (s.min, s.max));
                let axis = fit_axis(*quantity, min, max, rows);
                let labels = y_labels(&axis, rows);
                (*quantity, *area, x_labels, axis, labels)
            })
            .collect();
        // One label width for all charts: the same plot width, so one dot grid and every chart steps at once.
        let first_x_label = format!("-{}", short_duration(self.trace.window()));
        let left = fitted
            .iter()
            .flat_map(|(.., labels)| labels.iter().map(|l| Span::raw(l.as_str()).width()))
            .chain([Span::raw(first_x_label.as_str()).width().saturating_sub(1)])
            .max()
            .unwrap_or(0);
        for (quantity, area, x_labels, axis, labels) in fitted {
            let labels = labels.into_iter().map(|l| format!("{l:>left$}")).collect();
            self.draw_chart(frame, quantity, area, x_labels, &axis, labels, left);
        }
    }

    /// The top line: what this is, VBUS while its chart is hidden, and anything wrong.
    fn header_line(&self) -> Line<'_> {
        let mut spans = vec![Span::styled(
            "power plot",
            Style::new().add_modifier(Modifier::BOLD),
        )];
        if !self.show_voltage
            && let Some(v) = self.trace.stats(Quantity::Voltage)
        {
            let style = self.palette.of(Quantity::Voltage);
            spans.push(Span::styled("  VBUS ", style.add_modifier(Modifier::BOLD)));
            spans.push(Span::styled(
                meter_trace::format_value(v.last, "V"),
                Style::new().add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(
                format!(
                    "  min {}  max {}",
                    meter_trace::format_value(v.min, "V"),
                    meter_trace::format_value(v.max, "V")
                ),
                self.palette.dim,
            ));
        }
        if self.paused {
            spans.push(Span::styled("  paused", self.palette.warn));
        }
        if let Some(note) = &self.note {
            spans.push(Span::styled(format!("  {note}"), self.palette.warn));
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
        Line::from(spans)
    }

    /// The bottom line: how readings come, the window and the keys.
    fn footer_line(&self) -> Line<'_> {
        let source = match self.source {
            Source::Every(i) => format!("every {}", short_duration(i)),
            Source::OnChange(i) => format!("on change, {}", short_duration(i)),
            Source::Samples(_) => "every sample".to_owned(),
        };
        let volts = if self.show_voltage {
            "v hide VBUS"
        } else {
            "v VBUS chart"
        };
        Line::from(Span::styled(
            format!(
                "{source}  window {}  {} points    s/S speed  {volts}  space pause  +/- zoom  q quit",
                short_duration(self.trace.window()),
                self.trace.points().len(),
            ),
            self.palette.dim,
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the pieces draw() fits across all charts"
    )]
    fn draw_chart(
        &self,
        frame: &mut Frame,
        quantity: Quantity,
        area: Rect,
        x_labels: bool,
        axis: &meter_trace::Axis,
        y_labels: Vec<String>,
        left: usize,
    ) {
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

        let window = self.trace.window();
        let first_x_label = format!("-{}", short_duration(window));
        let (lo, hi, slices) = self.time_range(area.width, left);
        let data = self.trace.envelope(quantity, lo, hi, slices);

        let x_axis = Axis::default().bounds([lo, hi]).style(self.palette.dim);
        let x_axis = if x_labels {
            x_axis.labels([
                first_x_label,
                format!("-{}", short_duration(window / 2)),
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
            // The title sits on the dim border: without DIM taken off, its name and value would be bold and dim at
            // once, which a terminal with one intensity shows as whichever it was sent last.
            Block::bordered()
                .title(Line::from(title))
                .title_style(Style::new().remove_modifier(Modifier::DIM))
                .border_style(self.palette.dim),
        )
        .x_axis(x_axis)
        .y_axis(y_axis);
        frame.render_widget(chart, area);
    }
}

impl Plot {
    /// The time range of a chart `width` cells wide and how many dot columns it has less one: the right edge is
    /// `now` rounded down to a whole dot, so as time goes on every point moves by whole dots and a dot stays a dot
    /// instead of flickering between neighbours. ratatui maps x to dot `round((x - lo) * (dots - 1) / (hi - lo))`,
    /// and lays out the y labels (and the first x label, less one) left of the axis, at most a third of the width.
    fn time_range(&self, width: u16, left: usize) -> (f64, f64, usize) {
        let inner = usize::from(width.saturating_sub(2));
        let left = left.min(inner / 3);
        let dots = inner.saturating_sub(left + 1) * 2;
        let window_s = self.trace.window().as_secs_f64();
        if dots < 2 {
            return (self.now_s - window_s, self.now_s, 0);
        }
        #[expect(clippy::cast_precision_loss, reason = "a terminal's width")]
        let dot_s = window_s / (dots - 1) as f64;
        let hi = (self.now_s / dot_s).floor() * dot_s;
        (hi - window_s, hi, dots - 1)
    }
}

/// `d` in one unit, as short as it reads: `5m`, `1.5s`, `500ms`, `625µs`.
fn short_duration(d: Duration) -> String {
    let trim = |v: f64| {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let secs = d.as_secs_f64();
    if secs >= 60.0 && d.as_secs().is_multiple_of(60) && d.subsec_nanos() == 0 {
        format!("{}m", d.as_secs() / 60)
    } else if secs >= 1.0 {
        format!("{}s", trim(secs))
    } else if secs >= 1e-3 {
        format!("{}ms", trim(secs * 1e3))
    } else {
        format!("{}µs", trim(secs * 1e6))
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
            Instant::now(),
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
        plot.now_s = 9.8;
        let hidden = screen(&plot, 100, 30);
        assert!(
            hidden.contains("VBUS 5.011 V  min 5.010 V  max 5.012 V"),
            "{hidden}"
        );
        assert!(
            !hidden.contains("┌ VBUS"),
            "no voltage chart by default: {hidden}"
        );
        insta::assert_snapshot!(hidden);
        plot.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        insta::assert_snapshot!(screen(&plot, 100, 30));
    }

    #[test]
    fn all_charts_share_one_plot_width() {
        let mut plot = plain_plot(10);
        plot.show_voltage = true;
        for i in 0..100 {
            // Labels of 1.5 A, 7.5 W and 5.00 V differ in width.
            plot.on_reading(f64::from(i) * 0.1, &reading(5_000, 1_000 + i * 10));
        }
        plot.now_s = 9.9;
        let s = screen(&plot, 100, 30);
        let axis_columns: std::collections::BTreeSet<usize> = s
            .lines()
            .filter(|l| l.starts_with('│'))
            .filter_map(|l| l.chars().skip(1).position(|c| c == '│' || c == '└'))
            // The right border is not the axis.
            .filter(|column| *column < 50)
            .collect();
        assert_eq!(
            axis_columns.len(),
            1,
            "one y axis column: {axis_columns:?}\n{s}"
        );
    }

    #[test]
    fn time_steps_under_a_dot_draw_the_same_screen() {
        let mut plot = plain_plot(10);
        for i in 0..400 {
            plot.on_reading(f64::from(i) * 0.05, &reading(5_000, 10 + (i * 7) % 13));
        }
        plot.now_s = 20.0;
        let (_, _, slices) = plot.time_range(100, 5);
        #[expect(clippy::cast_precision_loss, reason = "a test")]
        let dot = 10.0 / slices as f64;
        // Somewhere inside one dot, then a whole dot later.
        plot.now_s = 20.0 - (20.0 % dot) + dot * 0.1;
        let a = screen(&plot, 100, 24);
        plot.now_s += dot * 0.8;
        assert_eq!(a, screen(&plot, 100, 24), "under a dot: nothing moves");
        plot.now_s += dot * 0.2;
        assert_ne!(a, screen(&plot, 100, 24), "a dot later: the trace moved");
    }

    #[test]
    fn a_chart_title_is_bold_and_only_its_statistics_dim() {
        let mut plot = Plot::new(
            Source::Every(Duration::from_millis(200)),
            Duration::from_secs(4),
            Palette::new(true, false),
            Instant::now(),
        );
        for i in 0..20 {
            plot.on_reading(f64::from(i) * 0.2, &reading(4_900, 1_400 + i));
        }
        plot.now_s = 3.8;
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|f| plot.draw(f)).unwrap();
        let buffer = terminal.backend().buffer();
        let row = (0..buffer.area.height)
            .find(|&y| buffer[(1, y)].symbol() == " " && buffer[(2, y)].symbol() == "C")
            .expect("the current chart's title row");
        let cell = |x: u16| &buffer[(x, row)];
        let line: String = (0..40).map(|x| cell(x).symbol()).collect();
        assert!(line.starts_with("┌ Current 1.419 A  min"), "{line}");
        // " Current " and "1.419 A" are bold only, the statistics dim only, the border dim.
        for x in 2..17 {
            let m = cell(x).modifier;
            assert!(
                cell(x).symbol() == " " || m == Modifier::BOLD,
                "{x}: {m:?} in {line}"
            );
        }
        assert_eq!(cell(19).modifier, Modifier::DIM, "min, in {line}");
        assert_eq!(cell(0).modifier, Modifier::DIM, "the border, in {line}");
    }

    #[test]
    fn a_load_in_amps_and_the_header_flags() {
        let mut plot = plain_plot(4);
        for i in 0..40 {
            plot.on_reading(f64::from(i) * 0.1, &reading(4_900, 100 + i * 45));
        }
        plot.now_s = 3.9;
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
        use portwright_core::mock::MockDeviceExt as _;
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
                    plot.on_update(u);
                }
            }
        })
        .await
        .expect("20 samples within 5 s");
        assert_eq!(plot.malformed, 0);
        let times: Vec<f64> = plot.trace.points().map(|p| p.t_s).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
        // Device times put on the host's clock: since the plot started, no later than now.
        let now = plot.started.elapsed().as_secs_f64();
        assert!(
            times.iter().all(|t| *t >= -0.1 && *t <= now),
            "{now}: {times:?}"
        );
        dongle.close().await.unwrap();
    }

    #[test]
    fn durations_read_short() {
        let ms = Duration::from_millis;
        assert_eq!(short_duration(ms(1_500)), "1.5s");
        assert_eq!(short_duration(ms(1_875)), "1.875s");
        assert_eq!(short_duration(ms(500)), "500ms");
        assert_eq!(short_duration(ms(300_000)), "5m");
        assert_eq!(short_duration(ms(90_000)), "90s");
        assert_eq!(short_duration(Duration::from_micros(625)), "625µs");
        assert_eq!(short_duration(ms(30_000)), "30s");
    }

    #[test]
    fn s_steps_from_a_second_to_every_sample_and_round() {
        let speeds = Speeds::new(Some(0.010));
        let mut source = Source::Every(Duration::from_secs(1));
        let mut seen = vec![];
        for _ in 0..9 {
            source = speeds.faster(source);
            seen.push(match source {
                Source::Every(d) => humantime::format_duration(d).to_string(),
                Source::Samples(_) => "samples".to_owned(),
                Source::OnChange(_) => "on change".to_owned(),
            });
        }
        assert_eq!(
            seen,
            [
                "500ms", "200ms", "100ms", "50ms", "20ms", "10ms", "samples", "1s", "500ms"
            ]
        );
        // S goes back down; from the slowest it wraps to every sample.
        assert!(
            matches!(speeds.slower(Source::Every(Duration::from_millis(20))), Source::Every(d) if d == Duration::from_millis(50))
        );
        assert!(matches!(
            speeds.slower(Source::Every(Duration::from_secs(1))),
            Source::Samples(_)
        ));
        assert!(
            matches!(speeds.slower(Source::Samples(SAMPLES_BATCH_AGE)), Source::Every(d) if d == Duration::from_millis(10))
        );
        // An interval off the ladder steps to the next one on it.
        assert!(
            matches!(speeds.faster(Source::Every(Duration::from_millis(300))), Source::Every(d) if d == Duration::from_millis(200))
        );
        assert!(
            matches!(speeds.faster(Source::OnChange(Duration::from_millis(100))), Source::Every(d) if d == Duration::from_millis(50))
        );
    }

    #[test]
    fn without_samples_the_fastest_wraps_to_the_slowest() {
        let mut speeds = Speeds::new(Some(0.020));
        speeds.samples = Some(false);
        assert!(
            matches!(speeds.faster(Source::Every(Duration::from_millis(20))), Source::Every(d) if d == Duration::from_secs(1))
        );
        assert!(
            matches!(speeds.slower(Source::Every(Duration::from_secs(1))), Source::Every(d) if d == Duration::from_millis(20))
        );
        assert_eq!(
            Speeds::new(Some(5.0)).every,
            [Duration::from_secs(1)],
            "never empty"
        );
        assert_eq!(Speeds::new(None).every.len(), SPEEDS.len());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn s_switches_the_mock_to_every_sample_and_back() {
        use portwright_core::mock::MockDeviceExt as _;
        let mock = portwright_core::mock::MockDevice::start("cli/power_plot_speed");
        let dongle = mock.open().await.unwrap();
        let start = Source::Every(Duration::from_millis(10));
        let mut observer = crate::commands::power::observe_meter(&dongle, start)
            .await
            .unwrap();
        let mut plot = plain_plot(30);
        plot.source = start;
        plot.speeds = Speeds::new(Some(0.010));
        let s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        plot.on_key(s);
        switch_source(&mut plot, &dongle, &mut observer)
            .await
            .unwrap();
        assert!(
            matches!(plot.source, Source::Samples(_)),
            "{:?}",
            plot.source
        );
        assert_eq!(plot.speeds.samples, Some(true));
        // 30 s of 10 ms readings is 3,000 readings: as many samples take 1.875 s.
        assert_eq!(plot.trace.window(), Duration::from_millis(1_875));
        let samples = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let ObserveEvent::Update(u) = observer.recv_event().await.unwrap()
                    && matches!(u.value.reading, Some(BatchedOwned::Samples(_)))
                {
                    break;
                }
            }
        })
        .await;
        assert!(samples.is_ok(), "a batch of samples within 5 s");
        plot.on_key(s);
        switch_source(&mut plot, &dongle, &mut observer)
            .await
            .unwrap();
        assert!(matches!(plot.source, Source::Every(d) if d == Duration::from_secs(1)));
        assert_eq!(
            plot.trace.window(),
            Duration::from_secs(3_000),
            "as many 1 s readings take 50 min"
        );
        assert!(plot.note.is_none());
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_readings_reach_the_plot() {
        use portwright_core::mock::MockDeviceExt as _;
        let mock = portwright_core::mock::MockDevice::start("cli/power_plot");
        let dongle = mock.open().await.unwrap();
        let interval = Duration::from_millis(20);
        let mut observer = crate::commands::power::observe_meter(&dongle, Source::Every(interval))
            .await
            .unwrap();
        let mut plot = plain_plot(30);
        for _ in 0..3 {
            let event = tokio::time::timeout(Duration::from_secs(5), observer.recv_event())
                .await
                .expect("an update within 5 s")
                .unwrap();
            if let ObserveEvent::Update(u) = event {
                plot.on_update(u);
            }
        }
        assert!(plot.trace.points().len() >= 1, "readings went in");
        plot.tick(Instant::now());
        let s = screen(&plot, 100, 24);
        assert!(!s.contains("waiting for readings"), "{s}");
        dongle.close().await.unwrap();
    }
}
