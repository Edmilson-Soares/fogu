//! `fogu:plot`: the SVG of a chart. What it has comes as JSON, that the module makes of its `Figure`.

use crate::buffer::Buffer;
use crate::per_thread;
use crate::runtime::text::{bytes, Str};
use serde_json::Value;
use std::fmt::Write;

const PALETTE: &[&str] = &["#f97316", "#2563eb", "#16a34a", "#dc2626", "#9333ea", "#0891b2", "#ca8a04", "#db2777", "#4b5563", "#65a30d"];

per_thread! { static OUT: Buffer = Buffer::new(); }

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[derive(Clone)]
enum Kind {
    Line,
    Scatter,
    Area,
    Bar,
}

#[derive(Clone)]
struct Series {
    kind: Kind,
    x: Vec<f64>,
    y: Vec<f64>,
    label: Option<String>,
    color: String,
    width: f64,
    dash: bool,
    marker: bool,
    size: f64,
    opacity: f64,
}

struct Pie {
    labels: Vec<String>,
    values: Vec<f64>,
    donut: bool,
}

struct Figure {
    width: f64,
    height: f64,
    title: Option<String>,
    xlabel: Option<String>,
    ylabel: Option<String>,
    dark: bool,
    grid: bool,
    legend: bool,
    ymin: Option<f64>,
    ymax: Option<f64>,
    xmin: Option<f64>,
    xmax: Option<f64>,
    categories: Vec<String>,
    series: Vec<Series>,
    pie: Option<Pie>,
    hlines: Vec<(f64, String)>,
    vlines: Vec<(f64, String)>,
    notes: Vec<(f64, f64, String)>,
    background: Option<String>,
}

/// An axis range that can be drawn: finite, increasing, with a width that is itself finite (an
/// empty range `xmin == xmax` or values like ±1e308 gave NaN coordinates in the SVG).
fn sane_range(lo: f64, hi: f64) -> (f64, f64) {
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    let (lo, hi) = if hi < lo { (hi, lo) } else { (lo, hi) };
    let (lo, hi) = (lo.max(-f64::MAX / 4.0), hi.min(f64::MAX / 4.0));
    if hi > lo {
        return (lo, hi);
    }
    let d = (lo.abs() * 0.01).max(0.5);
    (lo - d, hi + d)
}

/// "Nice" tick values covering [lo, hi] (1-2-5 steps).
fn ticks(lo: f64, hi: f64, target: usize) -> Vec<f64> {
    if hi <= lo {
        return vec![lo];
    }
    let raw = (hi - lo) / target.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag);
    let start = (lo / step).ceil() * step;
    // counted, and not added: a step can be too small to change a large number
    (0..=2 * target.max(5)).map(|i| start + i as f64 * step).take_while(|v| *v <= hi + step * 1e-9).map(|v| if v.abs() < step * 1e-9 { 0.0 } else { v }).collect()
}

fn fmt_tick(v: f64) -> String {
    let a = v.abs();
    if a >= 1e6 {
        format!("{}M", ((v / 1e6) * 100.0).round() / 100.0)
    } else if a >= 1e4 {
        format!("{}k", ((v / 1e3) * 100.0).round() / 100.0)
    } else {
        ((v * 1e6).round() / 1e6).to_string()
    }
}

impl Figure {
    fn colors(&self) -> (&str, &str, &str, &str) {
        // background, text, grid, axis
        if self.dark { ("#0b0d12", "#e5e7eb", "#1f2937", "#6b7280") } else { ("#ffffff", "#1f2937", "#e5e7eb", "#9ca3af") }
    }

    fn render(&self) -> String {
        let (w, h) = (self.width, self.height);
        let (bg, fg, grid_c, axis_c) = self.colors();
        let bg = &esc(self.background.as_deref().unwrap_or(bg));
        let mut s = String::new();
        let _ = write!(
            s,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" font-family=\"Inter, Segoe UI, Helvetica, Arial, DejaVu Sans, sans-serif\" font-size=\"12\">\
             <rect width=\"{w}\" height=\"{h}\" fill=\"{bg}\"/>"
        );
        let top = if self.title.is_some() { 44.0 } else { 18.0 };
        if let Some(t) = &self.title {
            let _ = write!(s, "<text x=\"{}\" y=\"28\" text-anchor=\"middle\" font-size=\"16\" font-weight=\"600\" fill=\"{fg}\">{}</text>", w / 2.0, esc(t));
        }
        if let Some(p) = &self.pie {
            self.render_pie(&mut s, p, top, fg);
            s.push_str("</svg>");
            return s;
        }
        let legend_items: Vec<&Series> = self.series.iter().filter(|x| x.label.is_some()).collect();
        let show_legend = self.legend && !legend_items.is_empty();
        let left = 62.0 + if self.ylabel.is_some() { 16.0 } else { 0.0 };
        let right = if show_legend { 150.0 } else { 20.0 };
        let bottom = 40.0 + if self.xlabel.is_some() { 18.0 } else { 0.0 };
        let (pw, ph) = ((w - left - right).max(10.0), (h - top - bottom).max(10.0));

        // data ranges
        let cat = !self.categories.is_empty();
        let bars: Vec<&Series> = self.series.iter().filter(|x| matches!(x.kind, Kind::Bar)).collect();
        let all_y = self.series.iter().flat_map(|x| x.y.iter().copied()).chain(self.hlines.iter().map(|l| l.0)).filter(|v| v.is_finite());
        let (mut y0, mut y1) = all_y.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        if !y0.is_finite() {
            (y0, y1) = (0.0, 1.0);
        }
        if !bars.is_empty() || self.series.iter().any(|x| matches!(x.kind, Kind::Area)) {
            y0 = y0.min(0.0);
            y1 = y1.max(0.0);
        }
        if y0 == y1 {
            y0 -= 1.0;
            y1 += 1.0;
        }
        let (y0, y1) = sane_range(y0, y1);
        // computed so that it cannot overflow (y1 - y0 can for ±1e308)
        let pad = y1 * 0.05 - y0 * 0.05;
        let (mut y0, mut y1) = sane_range(self.ymin.unwrap_or(if y0 == 0.0 { 0.0 } else { y0 - pad }), self.ymax.unwrap_or(y1 + pad));
        let yt = ticks(y0, y1, 6);
        if self.ymin.is_none() {
            y0 = y0.min(*yt.first().unwrap_or(&y0));
        }
        if self.ymax.is_none() {
            y1 = y1.max(*yt.last().unwrap_or(&y1));
        }
        let (x0, x1) = if cat {
            (-0.5, self.categories.len() as f64 - 0.5)
        } else {
            let all_x = self.series.iter().flat_map(|x| x.x.iter().copied()).chain(self.vlines.iter().map(|l| l.0)).filter(|v| v.is_finite());
            let (a, b) = all_x.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
            let (a, b) = if a.is_finite() { (a, b) } else { (0.0, 1.0) };
            let (a, b) = if a == b { (a - 1.0, b + 1.0) } else { (a, b) };
            sane_range(self.xmin.unwrap_or(a), self.xmax.unwrap_or(b))
        };
        let sx = |x: f64| left + (x - x0) / (x1 - x0) * pw;
        let sy = |y: f64| top + ph - (y - y0) / (y1 - y0) * ph;

        // grid + y ticks
        for t in &yt {
            if *t < y0 - 1e-9 || *t > y1 + 1e-9 {
                continue;
            }
            let y = sy(*t);
            if self.grid {
                let _ = write!(s, "<line x1=\"{left}\" x2=\"{}\" y1=\"{y:.2}\" y2=\"{y:.2}\" stroke=\"{grid_c}\"/>", left + pw);
            }
            let _ = write!(s, "<text x=\"{}\" y=\"{:.2}\" text-anchor=\"end\" fill=\"{fg}\" opacity=\"0.75\">{}</text>", left - 8.0, y + 4.0, fmt_tick(*t));
        }
        // x ticks
        if cat {
            let n = self.categories.len();
            let every = (n as f64 / (pw / 60.0)).ceil().max(1.0) as usize;
            for (i, c) in self.categories.iter().enumerate() {
                if i % every != 0 {
                    continue;
                }
                let _ = write!(s, "<text x=\"{:.2}\" y=\"{}\" text-anchor=\"middle\" fill=\"{fg}\" opacity=\"0.75\">{}</text>", sx(i as f64), top + ph + 18.0, esc(c));
            }
        } else {
            for t in ticks(x0, x1, (pw / 90.0).max(2.0) as usize) {
                let x = sx(t);
                if self.grid {
                    let _ = write!(s, "<line x1=\"{x:.2}\" x2=\"{x:.2}\" y1=\"{top}\" y2=\"{}\" stroke=\"{grid_c}\" opacity=\"0.6\"/>", top + ph);
                }
                let _ = write!(s, "<text x=\"{x:.2}\" y=\"{}\" text-anchor=\"middle\" fill=\"{fg}\" opacity=\"0.75\">{}</text>", top + ph + 18.0, fmt_tick(t));
            }
        }
        // axes
        let _ = write!(s, "<line x1=\"{left}\" x2=\"{}\" y1=\"{}\" y2=\"{}\" stroke=\"{axis_c}\"/>", left + pw, top + ph, top + ph);
        let _ = write!(s, "<line x1=\"{left}\" x2=\"{left}\" y1=\"{top}\" y2=\"{}\" stroke=\"{axis_c}\"/>", top + ph);
        if let Some(l) = &self.xlabel {
            let _ = write!(s, "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" fill=\"{fg}\">{}</text>", left + pw / 2.0, h - 10.0, esc(l));
        }
        if let Some(l) = &self.ylabel {
            let (lx, ly) = (16.0, top + ph / 2.0);
            let _ = write!(s, "<text x=\"{lx}\" y=\"{ly}\" text-anchor=\"middle\" fill=\"{fg}\" transform=\"rotate(-90 {lx} {ly})\">{}</text>", esc(l));
        }

        let _ = write!(s, "<defs><clipPath id=\"plot\"><rect x=\"{left}\" y=\"{top}\" width=\"{pw}\" height=\"{ph}\"/></clipPath></defs><g clip-path=\"url(#plot)\">");
        // bars (grouped)
        let nb = bars.len().max(1) as f64;
        let group = 0.8;
        let bw = pw / (x1 - x0) * group / nb;
        for (bi, b) in bars.iter().enumerate() {
            for (x, y) in b.x.iter().zip(&b.y).filter(|(_, y)| y.is_finite()) {
                let cx = sx(*x) - bw * nb / 2.0 + bw * bi as f64;
                let (ya, yb) = (sy(y.max(0.0)), sy(y.min(0.0)));
                let _ = write!(
                    s,
                    "<rect x=\"{cx:.2}\" y=\"{ya:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\" opacity=\"{}\" rx=\"2\"/>",
                    (bw - 2.0).max(1.0),
                    (yb - ya).max(0.0),
                    b.color,
                    b.opacity
                );
            }
        }
        for sr in self.series.iter().filter(|x| !matches!(x.kind, Kind::Bar)) {
            let pts: Vec<(f64, f64)> = sr.x.iter().zip(&sr.y).filter(|(x, y)| x.is_finite() && y.is_finite()).map(|(x, y)| (sx(*x), sy(*y))).collect();
            let path = |pts: &[(f64, f64)]| pts.iter().enumerate().map(|(i, (x, y))| format!("{}{:.2},{:.2}", if i == 0 { "M" } else { "L" }, x, y)).collect::<String>();
            match sr.kind {
                Kind::Area if !pts.is_empty() => {
                    let base = sy(0f64.clamp(y0, y1));
                    let d = format!("{}L{:.2},{base:.2}L{:.2},{base:.2}Z", path(&pts), pts.last().unwrap().0, pts[0].0);
                    let _ = write!(s, "<path d=\"{d}\" fill=\"{}\" opacity=\"{}\"/>", sr.color, 0.25 * sr.opacity);
                    let _ = write!(s, "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"/>", path(&pts), sr.color, sr.width);
                }
                Kind::Line => {
                    let dash = if sr.dash { " stroke-dasharray=\"6 4\"" } else { "" };
                    let _ = write!(
                        s,
                        "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" opacity=\"{}\"{dash}/>",
                        path(&pts),
                        sr.color,
                        sr.width,
                        sr.opacity
                    );
                    if sr.marker {
                        for (x, y) in &pts {
                            let _ = write!(s, "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{}\" fill=\"{}\" stroke=\"{bg}\" stroke-width=\"1.5\"/>", sr.size, sr.color);
                        }
                    }
                }
                Kind::Scatter => {
                    for (x, y) in &pts {
                        let _ = write!(s, "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{}\" fill=\"{}\" opacity=\"{}\"/>", sr.size, sr.color, 0.8 * sr.opacity);
                    }
                }
                _ => {}
            }
        }
        for (y, c) in &self.hlines {
            let _ = write!(s, "<line x1=\"{left}\" x2=\"{}\" y1=\"{:.2}\" y2=\"{:.2}\" stroke=\"{c}\" stroke-dasharray=\"5 4\"/>", left + pw, sy(*y), sy(*y));
        }
        for (x, c) in &self.vlines {
            let _ = write!(s, "<line x1=\"{:.2}\" x2=\"{:.2}\" y1=\"{top}\" y2=\"{}\" stroke=\"{c}\" stroke-dasharray=\"5 4\"/>", sx(*x), sx(*x), top + ph);
        }
        s.push_str("</g>");
        for (x, y, t) in &self.notes {
            let _ = write!(s, "<text x=\"{:.2}\" y=\"{:.2}\" fill=\"{fg}\">{}</text>", sx(*x), sy(*y), esc(t));
        }
        if show_legend {
            let lx = left + pw + 16.0;
            for (i, sr) in legend_items.iter().enumerate() {
                let ly = top + 8.0 + i as f64 * 20.0;
                match sr.kind {
                    Kind::Line => {
                        let dash = if sr.dash { " stroke-dasharray=\"5 3\"" } else { "" };
                        let _ = write!(s, "<line x1=\"{lx}\" x2=\"{}\" y1=\"{ly}\" y2=\"{ly}\" stroke=\"{}\" stroke-width=\"2.5\"{dash}/>", lx + 18.0, sr.color);
                    }
                    Kind::Scatter => {
                        let _ = write!(s, "<circle cx=\"{}\" cy=\"{ly}\" r=\"4.5\" fill=\"{}\"/>", lx + 9.0, sr.color);
                    }
                    _ => {
                        let _ = write!(s, "<rect x=\"{lx}\" y=\"{}\" width=\"18\" height=\"10\" rx=\"2\" fill=\"{}\"/>", ly - 5.0, sr.color);
                    }
                }
                let _ = write!(s, "<text x=\"{}\" y=\"{}\" fill=\"{fg}\">{}</text>", lx + 24.0, ly + 4.0, esc(sr.label.as_deref().unwrap_or("")));
            }
        }
        s.push_str("</svg>");
        s
    }

    fn render_pie(&self, s: &mut String, p: &Pie, top: f64, fg: &str) {
        let total: f64 = p.values.iter().filter(|v| **v > 0.0).sum();
        let legend_w = if self.legend { 170.0 } else { 0.0 };
        let r = ((self.width - legend_w).min(self.height - top) / 2.0 - 16.0).max(10.0);
        let (cx, cy) = ((self.width - legend_w) / 2.0, top + (self.height - top) / 2.0);
        let mut ang = -std::f64::consts::FRAC_PI_2;
        let bg = esc(self.background.as_deref().unwrap_or(self.colors().0));
        for (i, v) in p.values.iter().enumerate() {
            if *v <= 0.0 || total <= 0.0 {
                continue;
            }
            let frac = v / total;
            let a2 = ang + frac * std::f64::consts::TAU;
            let color = PALETTE[i % PALETTE.len()];
            if frac >= 0.9999 {
                let _ = write!(s, "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" fill=\"{color}\"/>");
            } else {
                let (x1, y1, x2, y2) = (cx + r * ang.cos(), cy + r * ang.sin(), cx + r * a2.cos(), cy + r * a2.sin());
                let large = if frac > 0.5 { 1 } else { 0 };
                let _ = write!(
                    s,
                    "<path d=\"M{cx:.2},{cy:.2}L{x1:.2},{y1:.2}A{r:.2},{r:.2} 0 {large} 1 {x2:.2},{y2:.2}Z\" fill=\"{color}\" stroke=\"{bg}\" stroke-width=\"2\"/>"
                );
            }
            if frac > 0.04 {
                let mid = (ang + a2) / 2.0;
                let lr = if p.donut { r * 0.8 } else { r * 0.62 };
                let _ = write!(
                    s,
                    "<text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" fill=\"#ffffff\" font-weight=\"600\">{}%</text>",
                    cx + lr * mid.cos(),
                    cy + lr * mid.sin() + 4.0,
                    (frac * 1000.0).round() / 10.0
                );
            }
            ang = a2;
        }
        if p.donut {
            let _ = write!(s, "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{:.2}\" fill=\"{bg}\"/>", r * 0.58);
        }
        if self.legend {
            let lx = self.width - legend_w + 10.0;
            for (i, l) in p.labels.iter().enumerate() {
                let ly = top + 10.0 + i as f64 * 20.0;
                let _ = write!(s, "<rect x=\"{lx}\" y=\"{}\" width=\"12\" height=\"12\" rx=\"2\" fill=\"{}\"/>", ly - 6.0, PALETTE[i % PALETTE.len()]);
                let _ = write!(s, "<text x=\"{}\" y=\"{}\" fill=\"{fg}\">{}</text>", lx + 18.0, ly + 4.0, esc(l));
            }
        }
    }
}

// ---- what the module gives ----

fn word(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().filter(|s| !s.is_empty()).map(String::from)
}

fn numbers(v: &Value) -> Vec<f64> {
    // what is not finite has no JSON: it is null, and it is not drawn
    v.as_array().map_or(Vec::new(), |l| l.iter().map(|n| n.as_f64().unwrap_or(f64::NAN)).collect())
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().map_or(Vec::new(), |l| l.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect())
}

impl Figure {
    fn of(v: &Value) -> Figure {
        let marks = |key: &str| {
            let one = |m: &Value| Some((m["at"].as_f64()?, esc(m["color"].as_str()?)));
            v[key].as_array().map_or(Vec::new(), |l| l.iter().filter_map(one).collect())
        };
        let series = |(i, s): (usize, &Value)| Series {
            kind: match s["kind"].as_str() {
                Some("line") => Kind::Line,
                Some("scatter") => Kind::Scatter,
                Some("area") => Kind::Area,
                _ => Kind::Bar,
            },
            x: numbers(&s["x"]),
            y: numbers(&s["y"]),
            label: word(s, "label"),
            color: word(s, "color").map_or_else(|| PALETTE[i % PALETTE.len()].into(), |c| esc(&c)),
            width: s["width"].as_f64().unwrap_or(2.0),
            dash: s["dash"] == true,
            marker: s["marker"] == true,
            size: s["size"].as_f64().unwrap_or(4.0),
            opacity: s["opacity"].as_f64().unwrap_or(1.0),
        };
        let note = |n: &Value| Some((n["x"].as_f64()?, n["y"].as_f64()?, n["text"].as_str()?.to_string()));
        Figure {
            width: v["width"].as_f64().unwrap_or(800.0).clamp(100.0, 20000.0),
            height: v["height"].as_f64().unwrap_or(450.0).clamp(80.0, 20000.0),
            title: word(v, "title"),
            xlabel: word(v, "xlabel"),
            ylabel: word(v, "ylabel"),
            dark: v["dark"] == true,
            grid: v["grid"] == true,
            legend: v["legend"] == true,
            ymin: v["ymin"].as_f64(),
            ymax: v["ymax"].as_f64(),
            xmin: v["xmin"].as_f64(),
            xmax: v["xmax"].as_f64(),
            categories: words(&v["categories"]),
            series: v["series"].as_array().map_or(Vec::new(), |l| l.iter().enumerate().map(series).collect()),
            pie: v["pie"].as_object().map(|p| Pie { labels: words(&p["labels"]), values: numbers(&p["values"]), donut: p["donut"] == true }),
            hlines: marks("hlines"),
            vlines: marks("vlines"),
            notes: v["notes"].as_array().map_or(Vec::new(), |l| l.iter().filter_map(note).collect()),
            background: word(v, "background"),
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_plot_svg(figure: Str) -> Str {
    let figure: Value = serde_json::from_slice(bytes(figure)).unwrap_or(Value::Null);
    OUT.get().set(Figure::of(&figure).render());
    OUT.get().pointer()
}
/// The name of a bar of a histogram.
#[no_mangle]
pub unsafe extern "C" fn fogu_plot_tick(v: f64) -> Str {
    OUT.get().set(fmt_tick(v));
    OUT.get().pointer()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_end() {
        assert_eq!(ticks(0.0, 10.0, 5), [0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        for (lo, hi) in [(1e16, 1e16 + 2.0), (-1e307, 1e307), (0.0, 1e-300), (1.0, 1.0)] {
            assert!(ticks(lo, hi, 6).len() < 20, "{lo} {hi}");
        }
    }

    #[test]
    fn no_nan_and_no_markup() {
        let v = serde_json::json!({ "title": "<b>", "background": "\"/><script>", "series": [
            { "kind": "bar", "x": [0, 1], "y": [null, 2], "color": "\"x" }, { "kind": "line", "x": [1e308, -1e308, null], "y": [1, 2, 3] }] });
        let svg = Figure::of(&v).render();
        assert!(!svg.contains("NaN") && !svg.contains("inf") && !svg.contains("<script") && !svg.contains("<b>"), "{svg}");
    }
}
