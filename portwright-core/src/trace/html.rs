//! A trace as one self-contained HTML page: the current over time with a mark at each console line, and the table
//! of [spans](super::spans). No script and nothing fetched: the page opens from a file, and a mark's tooltip and
//! link to its table row work in any browser.

use super::Trace;
use super::spans::{self, Current, Span};
use crate::meter_trace::{Axis, Quantity, format_value, nice_step};

/// Size of the plot area and its margins, in SVG units.
const PLOT_W: f64 = 1000.0;
const PLOT_H: f64 = 240.0;
const LEFT: f64 = 64.0;
const RIGHT: f64 = 16.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 32.0;

/// Most points the current's path gets: a trace with more readings is drawn as the lowest and highest reading of
/// each column.
const PATH_POINTS_MAX: usize = 4_000;

/// The page for `trace`, titled `title` (the trace's file name).
pub fn render(trace: &Trace, title: &str) -> String {
    let start = trace.start_s().unwrap_or(0.0);
    let spans = spans::spans(trace);
    let total = spans::total(trace);
    let mut page =
        String::with_capacity(64 * 1024 + trace.readings.len().min(PATH_POINTS_MAX) * 24);
    let title = escape(title);
    page.push_str(&format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<h1>{title}</h1>\n"
    ));
    page.push_str(&facts(trace, &spans, total));
    page.push_str(&plot(trace, &spans, start));
    page.push_str(&table(&spans, start));
    page.push_str("</body>\n</html>\n");
    page
}

const STYLE: &str = "
:root { --fg: #1d1f24; --muted: #5c6370; --grid: #e3e5e8; --line: #2563eb; --mark: #c2410c; --bg: #ffffff;
  --row: #f4f5f7; }
@media (prefers-color-scheme: dark) {
  :root { --fg: #e6e7ea; --muted: #9aa0aa; --grid: #30343b; --line: #60a5fa; --mark: #fb923c; --bg: #16181c;
    --row: #1f2228; }
}
body { font: 14px/1.45 system-ui, sans-serif; color: var(--fg); background: var(--bg); margin: 24px; }
h1 { font-size: 18px; margin: 0 0 4px; }
.facts { color: var(--muted); margin: 0 0 12px; }
svg { width: 100%; max-width: 1100px; height: auto; display: block; }
svg text { fill: var(--muted); font-size: 11px; }
.grid { stroke: var(--grid); stroke-width: 1; }
.current { fill: none; stroke: var(--line); stroke-width: 1.2; }
.mark { stroke: var(--mark); stroke-width: 1; opacity: 0.55; }
a:hover .mark, .mark:hover { stroke-width: 3; opacity: 1; }
table { border-collapse: collapse; margin-top: 16px; font-variant-numeric: tabular-nums; }
th, td { padding: 2px 10px; text-align: right; white-space: nowrap; }
th { color: var(--muted); font-weight: 600; border-bottom: 1px solid var(--grid); }
td.text { text-align: left; font-family: ui-monospace, monospace; white-space: pre; }
.lead { color: var(--muted); font-style: italic; font-family: inherit; }
tr:target { background: var(--row); outline: 1px solid var(--mark); }
tbody tr:hover { background: var(--row); }
";

fn facts(trace: &Trace, spans: &[Span], total: Current) -> String {
    let h = &trace.header;
    let span_s = match (trace.start_s(), trace.end_s()) {
        (Some(a), Some(b)) => b - a,
        _ => 0.0,
    };
    let mut parts = vec![
        format!("{} of device time", format_value(span_s, "s")),
        format!(
            "{} console lines",
            spans.iter().filter(|s| s.text.is_some()).count()
        ),
        format!("{} readings ({})", trace.readings.len(), escape(&h.meter)),
        format!("charge {}", format_value(total.charge_c, "C")),
    ];
    if let Some(mean) = total.mean_a {
        parts.push(format!("mean {}", format_value(mean, "A")));
    }
    if let Some(peak) = total.peak_a {
        parts.push(format!("peak {}", format_value(peak, "A")));
    }
    let mut source = format!("console {}", escape(&h.console));
    if let Some(baud) = h.baud {
        source.push_str(&format!(" at {baud} Bd"));
    }
    if let Some(serial) = &h.serial {
        source.push_str(&format!(", dongle {}", escape(serial)));
    }
    parts.push(source);
    format!("<p class=\"facts\">{}</p>\n", parts.join(" · "))
}

/// x of device time `t_s` in the plot.
struct XScale {
    start: f64,
    span: f64,
}

impl XScale {
    fn x(&self, t_s: f64) -> f64 {
        LEFT + (t_s - self.start) / self.span * PLOT_W
    }
}

fn plot(trace: &Trace, spans: &[Span], start: f64) -> String {
    let end = trace.end_s().unwrap_or(start);
    let xs = XScale {
        start,
        span: (end - start).max(1e-3),
    };
    let peak = trace
        .readings
        .iter()
        .map(|r| r.current_a)
        .fold(0.0_f64, f64::max);
    let axis = Axis::fit(Quantity::Current, 0.0, peak, 5);
    let y = |a: f64| TOP + PLOT_H - (a - axis.lo) / (axis.hi - axis.lo) * PLOT_H;
    let (w, h) = (LEFT + PLOT_W + RIGHT, TOP + PLOT_H + BOTTOM);
    let mut svg = format!(
        "<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"Current to the device under test over device time, \
         a mark at each console line\">\n"
    );
    for tick in axis.ticks() {
        let ty = y(tick);
        svg.push_str(&format!(
            "<line class=\"grid\" x1=\"{LEFT}\" x2=\"{x2}\" y1=\"{ty:.1}\" y2=\"{ty:.1}\"/>\
             <text x=\"{lx}\" y=\"{ly:.1}\" text-anchor=\"end\">{label} {unit}</text>\n",
            x2 = LEFT + PLOT_W,
            lx = LEFT - 6.0,
            ly = ty + 4.0,
            label = axis.label(tick),
            unit = axis.unit_label(),
        ));
    }
    let step = nice_step(xs.span / 10.0);
    let mut k = 0.0;
    while k * step <= xs.span + 1e-9 {
        let t = k * step;
        let tx = xs.x(start + t);
        svg.push_str(&format!(
            "<line class=\"grid\" x1=\"{tx:.1}\" x2=\"{tx:.1}\" y1=\"{TOP}\" y2=\"{yb}\"/>\
             <text x=\"{tx:.1}\" y=\"{ty}\" text-anchor=\"middle\">{label}</text>\n",
            yb = TOP + PLOT_H,
            ty = TOP + PLOT_H + 16.0,
            label = format_value(t, "s"),
        ));
        k += 1.0;
    }
    for (i, span) in spans.iter().enumerate() {
        let Some(text) = &span.text else { continue };
        let mx = xs.x(span.t_s);
        svg.push_str(&format!(
            "<a href=\"#l{i}\"><line class=\"mark\" x1=\"{mx:.1}\" x2=\"{mx:.1}\" y1=\"{TOP}\" \
             y2=\"{yb}\"><title>{t:.3} s  {text}</title></line></a>\n",
            yb = TOP + PLOT_H,
            t = span.t_s - start,
            text = escape(text),
        ));
    }
    svg.push_str("<path class=\"current\" d=\"");
    svg.push_str(&path(trace, &xs, y));
    svg.push_str("\"/>\n</svg>\n");
    svg
}

/// The current as a step path: each reading holds until the next. Above [PATH_POINTS_MAX] readings, the lowest
/// and highest of each column.
fn path(trace: &Trace, xs: &XScale, y: impl Fn(f64) -> f64) -> String {
    let readings = &trace.readings;
    let mut d = String::new();
    if readings.len() <= PATH_POINTS_MAX {
        for (i, r) in readings.iter().enumerate() {
            let (x, ry) = (xs.x(r.t_s), y(r.current_a));
            if i == 0 {
                d.push_str(&format!("M{x:.1},{ry:.1}"));
            } else {
                d.push_str(&format!("H{x:.1}V{ry:.1}"));
            }
        }
        return d;
    }
    let columns = PATH_POINTS_MAX / 2;
    let width = xs.span / columns as f64;
    let mut first = true;
    let mut at = 0;
    for c in 0..columns {
        let to = xs.start + width * (c + 1) as f64;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        while let Some(r) = readings.get(at).filter(|r| r.t_s < to || c + 1 == columns) {
            lo = lo.min(r.current_a);
            hi = hi.max(r.current_a);
            at += 1;
        }
        if lo > hi {
            continue;
        }
        let x = xs.x(xs.start + width * c as f64);
        let (ylo, yhi) = (y(lo), y(hi));
        if first {
            d.push_str(&format!("M{x:.1},{ylo:.1}V{yhi:.1}"));
            first = false;
        } else {
            d.push_str(&format!("H{x:.1}V{ylo:.1}V{yhi:.1}"));
        }
    }
    d
}

fn table(spans: &[Span], start: f64) -> String {
    let mut t = String::from(
        "<table>\n<thead><tr><th>t</th><th>span</th><th>mean</th><th>peak</th><th>charge</th>\
         <th class=\"text\">console line</th></tr></thead>\n<tbody>\n",
    );
    for (i, s) in spans.iter().enumerate() {
        t.push_str(&format!(
            "<tr id=\"l{i}\"><td>{t:.3} s</td><td>{span}</td><td>{mean}</td><td>{peak}</td>\
             <td>{charge}</td>{text}</tr>\n",
            t = s.t_s - start,
            span = format_value(s.duration_s(), "s"),
            mean = s
                .current
                .mean_a
                .map_or_else(|| "-".to_owned(), |a| format_value(a, "A")),
            peak = s
                .current
                .peak_a
                .map_or_else(|| "-".to_owned(), |a| format_value(a, "A")),
            charge = format_value(s.current.charge_c, "C"),
            text = match &s.text {
                Some(text) => format!("<td class=\"text\">{}</td>", escape(text)),
                None => "<td class=\"text lead\">before the first line</td>".to_owned(),
            },
        ));
    }
    t.push_str("</tbody>\n</table>\n");
    t
}

/// `text` with the characters HTML gives a meaning escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Event, Header, Line, Reading};
    use super::*;

    fn trace(readings: usize) -> Trace {
        let mut t = Trace::new(Header {
            format: super::super::FORMAT,
            serial: Some("0035".to_owned()),
            console: "plug".to_owned(),
            baud: Some(115_200),
            meter: "every 10ms".to_owned(),
            start_s: None,
        });
        for i in 0..readings {
            let t_s = 100.0 + i as f64 * 0.001;
            let current_a = if i % 100 < 20 { 0.031 } else { 0.0004 };
            t.push(Event::Meter(Reading {
                t_s,
                vbus_v: 5.07,
                current_a,
            }));
        }
        t.push(Event::Line(Line {
            t_s: 100.0,
            text: "radio: tx <16> bytes & \"more\"".to_owned(),
        }));
        t
    }

    #[test]
    fn page_is_whole_and_escapes_the_log() {
        let page = render(&trace(50), "run <1>.jsonl");
        assert!(page.starts_with("<!DOCTYPE html>"));
        assert!(page.ends_with("</html>\n"));
        assert!(page.contains("<title>run &lt;1&gt;.jsonl</title>"));
        assert!(page.contains("radio: tx &lt;16&gt; bytes &amp; &quot;more&quot;"));
        assert!(!page.contains("<script"), "no script");
        assert!(!page.contains("http"), "nothing fetched");
        assert!(page.contains("<tr id=\"l0\">"));
        assert!(page.contains("href=\"#l0\""));
    }

    #[test]
    fn long_traces_are_drawn_by_column() {
        let page = render(&trace(50_000), "long");
        let d = page
            .split("class=\"current\" d=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        let points = d.matches(['M', 'H']).count();
        assert!(points <= PATH_POINTS_MAX / 2, "{points}");
        assert!(points > 100, "{points}");
    }

    #[test]
    fn an_empty_trace_still_renders() {
        let page = render(&Trace::new(Header::default()), "empty");
        assert!(page.contains("0 console lines"));
    }
}
