//! Lightweight Operation Analyzer charts built from the existing fault and
//! metric reports. Aggregations are pure so they stay headless-testable.
use super::{col, row};
use crate::{i18n::tr, theme::role};
use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::cloud::{Fault, Metric};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bucket {
    pub label: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Share {
    pub label: String,
    pub count: usize,
    pub share: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComparisonCard {
    /// Locale key for the card heading.
    pub title: &'static str,
    pub current: String,
    pub previous: String,
    pub delta: Option<f64>,
    pub higher_is_better: bool,
}

fn parse_time(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        let value: i64 = raw.parse().ok()?;
        let (secs, nanos) = if value.abs() >= 100_000_000_000 {
            (value / 1000, ((value % 1000).abs() * 1_000_000) as u32)
        } else {
            (value, 0)
        };
        return Utc.timestamp_opt(secs, nanos).single();
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(raw) {
        return Some(parsed.with_timezone(&Utc));
    }
    let trimmed = raw
        .strip_suffix(" UTC")
        .or_else(|| raw.strip_suffix(" utc"))
        .unwrap_or(raw)
        .trim();
    for format in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(trimmed, format) {
            return Some(Utc.from_utc_datetime(&parsed));
        }
    }
    for format in ["%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(parsed) = NaiveDate::parse_from_str(trimmed, format)
            && let Some(time) = parsed.and_hms_opt(0, 0, 0)
        {
            return Some(Utc.from_utc_datetime(&time));
        }
    }
    None
}

fn bucket_label(raw: &str) -> String {
    parse_time(raw)
        .map(|time| time.format("%m-%d").to_string())
        .unwrap_or_else(|| {
            if raw.trim().is_empty() {
                "—".into()
            } else {
                raw.trim().to_owned()
            }
        })
}

/// Fault counts by date; rows without timestamps still produce one bucket.
pub(crate) fn fault_trend(faults: &[Fault]) -> Vec<Bucket> {
    let mut parsed: BTreeMap<(chrono::DateTime<chrono::Utc>, String), usize> = BTreeMap::new();
    let mut fallback: BTreeMap<String, usize> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for fault in faults {
        if let Some(time) = parse_time(&fault.timestamp) {
            let label = time.format("%m-%d").to_string();
            *parsed.entry((time, label)).or_default() += 1;
        } else {
            let label = if fault.timestamp.trim().is_empty() {
                "—".into()
            } else {
                fault.timestamp.trim().to_owned()
            };
            if !order.contains(&label) {
                order.push(label.clone());
            }
            *fallback.entry(label).or_default() += 1;
        }
    }
    let mut combined: BTreeMap<String, usize> = BTreeMap::new();
    for ((_, label), count) in parsed {
        *combined.entry(label).or_default() += count;
    }
    for label in order {
        if let Some(count) = fallback.remove(&label) {
            *combined.entry(label).or_default() += count;
        }
    }
    if combined.is_empty()
        && let Some(count) = fallback.values().next()
    {
        return vec![Bucket {
            label: "—".into(),
            count: *count,
        }];
    }
    combined
        .into_iter()
        .map(|(label, count)| Bucket { label, count })
        .collect()
}

fn fault_in_window(
    faults: &[Fault],
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
) -> Vec<&Fault> {
    faults
        .iter()
        .filter(|fault| {
            parse_time(&fault.timestamp).is_some_and(|time| time > start && time <= end)
        })
        .collect()
}

fn distinct(rows: &[&Fault], select: impl Fn(&Fault) -> &str) -> usize {
    rows.iter()
        .map(|fault| select(fault))
        .filter(|value| !value.trim().is_empty())
        .collect::<BTreeSet<_>>()
        .len()
}

fn percent_delta(current: f64, previous: f64) -> Option<f64> {
    if previous == 0. {
        (current > 0.).then_some(100.)
    } else {
        Some((current - previous) / previous * 100.)
    }
}

fn comparison(
    title: &'static str,
    current: f64,
    previous: f64,
    higher_is_better: bool,
) -> ComparisonCard {
    ComparisonCard {
        title,
        current: format_number(current),
        previous: format_number(previous),
        delta: percent_delta(current, previous),
        higher_is_better,
    }
}

fn format_number(value: f64) -> String {
    if (value.fract()).abs() < 0.005 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

/// Current-vs-previous period cards anchored at the newest report timestamp.
pub(crate) fn fault_comparisons(faults: &[Fault], days: u16) -> Vec<ComparisonCard> {
    let days = f64::from(days.max(1));
    let window = (days * 86_400.) as i64;
    let newest = faults
        .iter()
        .filter_map(|fault| parse_time(&fault.timestamp))
        .max();
    let (current, previous) = match newest {
        Some(end) => {
            let start = end - chrono::Duration::seconds(window);
            let prev_start = end - chrono::Duration::seconds(window * 2);
            (
                fault_in_window(faults, start, end),
                fault_in_window(faults, prev_start, start),
            )
        }
        None if !faults.is_empty() => (faults.iter().collect::<Vec<_>>(), Vec::new()),
        None => (Vec::new(), Vec::new()),
    };
    let current_count = current.len() as f64;
    let previous_count = previous.len() as f64;
    vec![
        comparison("cloud.total_faults", current_count, previous_count, false),
        comparison(
            "cloud.daily_average",
            current_count / days,
            previous_count / days,
            false,
        ),
        comparison(
            "cloud.affected_versions",
            distinct(&current, |f| &f.app_version) as f64,
            distinct(&previous, |f| &f.app_version) as f64,
            false,
        ),
        comparison(
            "cloud.affected_devices",
            distinct(&current, |f| &f.model) as f64,
            distinct(&previous, |f| &f.model) as f64,
            false,
        ),
    ]
}

/// Distribution of a fault dimension with counts and shares.
pub(crate) fn distribution(values: impl IntoIterator<Item = String>) -> Vec<Share> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0usize;
    for value in values {
        let value = value.trim();
        let label = if value.is_empty() { "—" } else { value };
        *counts.entry(label.to_owned()).or_default() += 1;
        total += 1;
    }
    let mut items: Vec<Share> = counts
        .into_iter()
        .map(|(label, count)| Share {
            label,
            count,
            share: if total == 0 {
                0.
            } else {
                count as f32 / total as f32
            },
        })
        .collect();
    items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    items
}

pub(crate) fn fault_distribution(faults: &[Fault], field: fn(&Fault) -> &str) -> Vec<Share> {
    distribution(faults.iter().map(|fault| field(fault).to_owned()))
}

type MetricGroup = BTreeMap<String, Vec<(Option<chrono::DateTime<chrono::Utc>>, String, f64)>>;

/// Series per metric name, ordered by timestamp when timestamps parse.
pub(crate) fn metric_series(metrics: &[Metric]) -> Vec<(String, Vec<(String, f64)>)> {
    let mut groups: MetricGroup = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for metric in metrics {
        if !order.contains(&metric.name) {
            order.push(metric.name.clone());
        }
        groups.entry(metric.name.clone()).or_default().push((
            parse_time(&metric.timestamp),
            metric.timestamp.clone(),
            metric.value,
        ));
    }
    order
        .into_iter()
        .map(|name| {
            let mut points = groups.remove(&name).unwrap_or_default();
            if points.iter().all(|(time, _, _)| time.is_some()) {
                points.sort_by_key(|(time, _, _)| *time);
            }
            let series = points
                .into_iter()
                .map(|(_, label, value)| (label, value))
                .collect();
            (name, series)
        })
        .collect()
}

fn average(values: &[&f64]) -> f64 {
    if values.is_empty() {
        0.
    } else {
        values.iter().map(|v| **v).sum::<f64>() / values.len() as f64
    }
}

/// Metric period cards compare the latest period with the preceding one.
pub(crate) fn metric_comparisons(metrics: &[Metric], name: &str, days: u16) -> Vec<ComparisonCard> {
    let points: Vec<(Option<chrono::DateTime<chrono::Utc>>, f64)> = metrics
        .iter()
        .filter(|metric| metric.name == name)
        .map(|metric| (parse_time(&metric.timestamp), metric.value))
        .collect();
    let window = i64::from(days.max(1)) * 86_400;
    let newest = points.iter().filter_map(|(time, _)| *time).max();
    let (current, previous): (Vec<f64>, Vec<f64>) = match newest {
        Some(end) => {
            let start = end - chrono::Duration::seconds(window);
            let prev_start = end - chrono::Duration::seconds(window * 2);
            points
                .iter()
                .filter_map(|(time, value)| time.map(|t| (t, *value)))
                .fold((Vec::new(), Vec::new()), |mut acc, (time, value)| {
                    if time > start && time <= end {
                        acc.0.push(value);
                    } else if time > prev_start && time <= start {
                        acc.1.push(value);
                    }
                    acc
                })
        }
        None if points.len() >= 2 => {
            let mid = points.len() / 2;
            (
                points[mid..].iter().map(|(_, v)| *v).collect(),
                points[..mid].iter().map(|(_, v)| *v).collect(),
            )
        }
        None => (points.iter().map(|(_, v)| *v).collect(), Vec::new()),
    };
    let current_values: Vec<&f64> = current.iter().collect();
    let previous_values: Vec<&f64> = previous.iter().collect();
    let unit = metrics
        .iter()
        .find(|metric| metric.name == name)
        .map(|metric| metric.unit.clone())
        .unwrap_or_default();
    let latest = newest
        .and_then(|end| {
            points
                .iter()
                .filter_map(|(time, value)| (*time == Some(end)).then_some(*value))
                .next_back()
        })
        .or_else(|| points.last().map(|(_, v)| *v))
        .unwrap_or(0.);
    let peak = points
        .iter()
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max)
        .max(0.);
    let mut cards = vec![
        comparison(
            "cloud.latest_value",
            latest,
            average(&previous_values),
            true,
        ),
        comparison(
            "cloud.period_average",
            average(&current_values),
            average(&previous_values),
            true,
        ),
        comparison(
            "cloud.period_peak",
            peak,
            previous_values.iter().map(|v| **v).fold(0., f64::max),
            true,
        ),
    ];
    for card in &mut cards {
        card.current = format!("{} {unit}", card.current);
        card.previous = format!("{} {unit}", card.previous);
    }
    cards
}

fn line_chart_svg(values: &[f64]) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let left = 8.;
    let right = 312.;
    let top = 8.;
    let bottom = 88.;
    let count = values.len();
    let mut points = String::new();
    let mut circles = String::new();
    for (index, value) in values.iter().enumerate() {
        let x = if count <= 1 {
            (left + right) / 2.
        } else {
            left + (right - left) * index as f64 / (count - 1) as f64
        };
        let y = if (max - min).abs() < f64::EPSILON {
            (top + bottom) / 2.
        } else {
            bottom - (value - min) / (max - min) * (bottom - top)
        };
        if index > 0 {
            points.push(' ');
        }
        let _ = write!(points, "{x:.1},{y:.1}");
        let _ = write!(
            circles,
            r#"<circle cx="{x:.1}" cy="{y:.1}" r="2.5" fill="currentColor"/>"#
        );
    }
    let grid = [0.25, 0.5, 0.75]
        .into_iter()
        .map(|fraction| {
            let y = top + (bottom - top) * fraction;
            format!(
                r#"<line x1="{left}" y1="{y:.1}" x2="{right}" y2="{y:.1}" stroke="currentColor" stroke-opacity="0.18" stroke-width="1"/>"#
            )
        })
        .collect::<String>();
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 100" fill="none"><g>{grid}</g><polyline points="{points}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>{circles}</svg>"#
    ))
}

fn card(title: impl IntoReactive<SharedString>, body: impl IntoElement) -> View {
    view()
        .flex_1()
        .min_w(px(220.))
        .flex_col()
        .gap_1p5()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .child(
            text(title)
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(body)
}

fn line_chart(
    id: &str,
    title: impl IntoReactive<SharedString>,
    values: &[f64],
    labels: &[String],
) -> View {
    let summary = format!(
        "{} / {}",
        values
            .iter()
            .map(|v| format_number(*v))
            .collect::<Vec<_>>()
            .join(" · "),
        labels.join(" · ")
    );
    let chart = match line_chart_svg(values) {
        Some(markup) => svg(ImageSrc::svg_markup(&markup))
            .w_full()
            .h(px(96.))
            .text_color(|| role("link-foreground"))
            .into_element(),
        None => text(tr("cloud.chart_empty"))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .into_element(),
    };
    let mut axis = view().w_full().flex_row().justify_between();
    if let Some(first) = labels.first() {
        axis = axis.child(
            text(first.clone())
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if labels.len() > 2 {
        axis = axis.child(
            text(labels[labels.len() / 2].clone())
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    if let Some(last) = labels.last()
        && labels.len() > 1
    {
        axis = axis.child(
            text(last.clone())
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    card(
        title,
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .test_id(id)
            .child(chart)
            .child(axis)
            .child(
                text(SharedString::from(summary))
                    .text_size(px(10.5))
                    .truncate()
                    .text_color(|| theme().muted_foreground),
            ),
    )
}

fn share_color(index: usize) -> AdaptiveColor {
    let names = crate::theme::GIT_LANES;
    role(names[index % names.len()])
}

fn share_chart(id: &str, title: impl IntoReactive<SharedString>, items: &[Share]) -> View {
    let body = if items.is_empty() {
        col()
            .gap_1()
            .child(
                text(tr("cloud.chart_empty"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element()
    } else {
        let mut stacked = view()
            .w_full()
            .h(px(10.))
            .flex_row()
            .rounded(px(3.))
            .overflow_hidden();
        for (index, item) in items.iter().enumerate() {
            stacked = stacked.child(
                view()
                    .h_full()
                    .w(relative(item.share))
                    .bg(move || share_color(index)),
            );
        }
        let mut list = col().w_full().gap_1().child(stacked);
        for (index, item) in items.iter().enumerate() {
            let color = share_color(index);
            list = list.child(
                row()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .test_id(&format!("{id}.{index}"))
                    .child(
                        text(item.label.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        view()
                            .w(px(84.))
                            .h(px(7.))
                            .rounded(px(3.))
                            .bg(|| theme().muted)
                            .child(
                                view()
                                    .h_full()
                                    .w(relative(item.share))
                                    .rounded(px(3.))
                                    .bg(move || color),
                            ),
                    )
                    .child(
                        text(format!("{} · {:.1}%", item.count, item.share * 100.))
                            .w(px(74.))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        list.into_element()
    };
    card(title, view().w_full().test_id(id).child(body))
}

fn comparison_cards(id: &str, cards: &[ComparisonCard]) -> View {
    let mut row_view = view().w_full().flex_row().flex_wrap().gap_2().test_id(id);
    for (index, card_data) in cards.iter().enumerate() {
        let delta_text = match card_data.delta {
            Some(delta) => {
                let arrow = if delta > 0.05 {
                    "▲"
                } else if delta < -0.05 {
                    "▼"
                } else {
                    "■"
                };
                format!("{arrow} {:.1}%", delta.abs())
            }
            None => "—".into(),
        };
        let has_delta = card_data.delta.is_some();
        let improving = card_data
            .delta
            .is_some_and(|delta| (delta >= 0.) == card_data.higher_is_better);
        let delta_color = move || {
            if has_delta {
                if improving {
                    crate::theme::success()
                } else {
                    theme().destructive
                }
            } else {
                theme().muted_foreground
            }
        };
        row_view = row_view.child(
            view()
                .test_id(&format!("{id}.{index}"))
                .min_w(px(136.))
                .flex_1()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(
                    text(tr(card_data.title))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(card_data.current.clone()))
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    row()
                        .gap_1()
                        .justify_between()
                        .child(
                            text(format!(
                                "{} {}",
                                tr("cloud.previous_period")(),
                                card_data.previous
                            ))
                            .text_size(px(10.5))
                            .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text(delta_text)
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(delta_color),
                        ),
                ),
        );
    }
    row_view
}

fn title_text(key: &'static str) -> SharedString {
    tr(key)()
}

/// Fault report dashboard: trend, distributions and period comparisons.
pub(crate) fn faults_dashboard(faults: &[Fault], days: u16) -> View {
    let trend = fault_trend(faults);
    let trend_values: Vec<f64> = trend.iter().map(|b| b.count as f64).collect();
    let trend_labels: Vec<String> = trend.iter().map(|b| b.label.clone()).collect();
    let versions = fault_distribution(faults, |f| &f.app_version);
    let systems = fault_distribution(faults, |f| &f.system_version);
    let models = fault_distribution(faults, |f| &f.model);
    let cards = fault_comparisons(faults, days);
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .test_id("cloud.dashboard")
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(line_chart(
                    "cloud.trend-chart",
                    title_text("cloud.trend_title"),
                    &trend_values,
                    &trend_labels,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(260.))
                        .flex_col()
                        .gap_1()
                        .child(
                            text(tr("cloud.period_title"))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().foreground),
                        )
                        .child(comparison_cards("cloud.comparison-cards", &cards)),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .test_id("cloud.distributions")
                .child(share_chart(
                    "cloud.dist-versions",
                    title_text("cloud.dist_versions"),
                    &versions,
                ))
                .child(share_chart(
                    "cloud.dist-systems",
                    title_text("cloud.dist_systems"),
                    &systems,
                ))
                .child(share_chart(
                    "cloud.dist-models",
                    title_text("cloud.dist_models"),
                    &models,
                )),
        )
}

/// Metric report dashboard: one trend per metric plus period cards and share.
pub(crate) fn metrics_dashboard(metrics: &[Metric], days: u16) -> View {
    let series = metric_series(metrics);
    let mut charts = view()
        .w_full()
        .flex_col()
        .gap_2()
        .test_id("cloud.metric-charts");
    for (index, (name, points)) in series.iter().enumerate() {
        let values: Vec<f64> = points.iter().map(|(_, value)| *value).collect();
        let labels: Vec<String> = points
            .iter()
            .map(|(label, _)| bucket_label(label))
            .collect();
        let cards = metric_comparisons(metrics, name, days);
        charts = charts.child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(name.clone())
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(line_chart(
                            &format!("cloud.metric-chart-{index}"),
                            SharedString::from(format!("{} · {}", name, tr("cloud.trend_title")())),
                            &values,
                            &labels,
                        ))
                        .child(view().flex_1().min_w(px(260.)).child(comparison_cards(
                            &format!("cloud.metric-comparison-{index}"),
                            &cards,
                        ))),
                ),
        );
    }
    // Distribution across metrics using the latest values as shares.
    let totals: Vec<(String, f64)> = metrics
        .iter()
        .fold(BTreeMap::new(), |mut map, metric| {
            *map.entry(metric.name.clone()).or_insert(0.) += metric.value.max(0.);
            map
        })
        .into_iter()
        .collect();
    let total: f64 = totals.iter().map(|(_, value)| *value).sum();
    let mut dist: Vec<Share> = totals
        .into_iter()
        .map(|(label, value)| Share {
            label,
            count: value.round() as usize,
            share: if total > 0. {
                (value / total) as f32
            } else {
                0.
            },
        })
        .collect();
    dist.sort_by(|a, b| b.share.total_cmp(&a.share));
    let share = share_chart(
        "cloud.metric-share",
        title_text("cloud.metric_share_title"),
        &dist,
    );
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .test_id("cloud.metrics-dashboard")
        .child(charts)
        .child(share)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fault(kind: &str, version: &str, system: &str, model: &str, timestamp: &str) -> Fault {
        Fault {
            kind: kind.into(),
            app_version: version.into(),
            system_version: system.into(),
            model: model.into(),
            timestamp: timestamp.into(),
            ..Default::default()
        }
    }

    #[test]
    fn trend_and_distribution_aggregate_existing_reports() {
        let faults = vec![
            fault(
                "Crash",
                "1.0",
                "HarmonyOS 5",
                "Phone",
                "2026-01-01 10:00:00",
            ),
            fault("OOM", "1.1", "HarmonyOS 5", "Phone", "2026-01-02 10:00:00"),
            fault(
                "Crash",
                "1.1",
                "HarmonyOS 6",
                "Tablet",
                "2026-01-02 11:00:00",
            ),
        ];
        let trend = fault_trend(&faults);
        assert_eq!(
            trend,
            vec![
                Bucket {
                    label: "01-01".into(),
                    count: 1
                },
                Bucket {
                    label: "01-02".into(),
                    count: 2
                },
            ]
        );
        let dist = fault_distribution(&faults, |f| &f.app_version);
        assert_eq!(dist[0].label, "1.1");
        assert_eq!(dist[0].count, 2);
        assert!((dist[0].share - 2.0 / 3.0).abs() < f32::EPSILON);
        assert_eq!(dist[1].label, "1.0");
        let systems = fault_distribution(&faults, |f| &f.system_version);
        assert_eq!(systems[0].label, "HarmonyOS 5");
    }

    #[test]
    fn period_comparison_uses_current_and_previous_windows() {
        let faults = vec![
            fault("Crash", "1.0", "sys", "Phone", "2026-01-01 10:00:00"),
            fault("Crash", "1.0", "sys", "Phone", "2026-01-05 10:00:00"),
            fault("Crash", "1.1", "sys", "Tablet", "2026-01-07 10:00:00"),
            fault("OOM", "1.2", "sys", "Watch", "2026-01-08 10:00:00"),
        ];
        let cards = fault_comparisons(&faults, 2);
        // Reference end 2026-01-08: current (Jan 6-8) has 2 faults, previous (Jan 4-6) has 1.
        assert_eq!(cards[0].current, "2");
        assert_eq!(cards[0].previous, "1");
        assert_eq!(cards[0].delta, Some(100.));
        let older = fault_comparisons(&faults[..2], 2);
        assert_eq!(older[0].current, "1"); // Jan 5
        assert_eq!(older[0].previous, "0"); // Jan 1 is outside the preceding window
    }

    #[test]
    fn metric_series_and_comparisons_handle_unordered_points() {
        let metrics = vec![
            Metric {
                name: "Frame rate".into(),
                value: 60.,
                unit: "fps".into(),
                timestamp: "2026-01-02 10:00:00".into(),
            },
            Metric {
                name: "Frame rate".into(),
                value: 50.,
                unit: "fps".into(),
                timestamp: "2026-01-01 10:00:00".into(),
            },
            Metric {
                name: "Memory".into(),
                value: 120.,
                unit: "MB".into(),
                timestamp: "2026-01-01 10:00:00".into(),
            },
        ];
        let series = metric_series(&metrics);
        assert_eq!(series[0].0, "Frame rate");
        assert_eq!(series[0].1[0].1, 50.);
        assert_eq!(series[0].1[1].1, 60.);
        let cards = metric_comparisons(&metrics, "Frame rate", 2);
        assert!(cards[0].current.contains("60"));
        assert!(cards[0].current.contains("fps"));
        let svg = line_chart_svg(&[50., 60., 55.]).unwrap();
        assert!(svg.contains("<polyline"));
        assert!(svg.contains("<circle"));
    }
}
