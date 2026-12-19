use super::*;

pub(super) fn fields(s: &QualitySettings) -> Vec<String> {
    let mut values = vec![
        s.swipes.to_string(),
        s.manual_seconds.to_string(),
        format!("{:.3}", s.frame_budget_ms),
        s.density.map(|d| d.to_string()).unwrap_or_default(),
    ];
    for t in &s.thresholds {
        values.extend([t.pass_max.to_string(), t.warn_max.to_string()]);
    }
    values
}

fn parse(mut s: QualitySettings, draft: &[String]) -> Option<QualitySettings> {
    let mut values = draft.iter().map(|v| v.trim());
    s.swipes = values.next()?.parse().ok()?;
    s.manual_seconds = values.next()?.parse().ok()?;
    s.frame_budget_ms = values.next()?.parse().ok()?;
    s.density = match values.next()? {
        "" => None,
        value => Some(value.parse().ok()?),
    };
    if !(1..=5).contains(&s.swipes)
        || !(1..=60).contains(&s.manual_seconds)
        || !(1.0..=1000.).contains(&s.frame_budget_ms)
        || s.density.is_some_and(|d| !(0.25..=10.).contains(&d))
    {
        return None;
    }
    for t in &mut s.thresholds {
        t.pass_max = values.next()?.parse().ok()?;
        t.warn_max = values.next()?.parse().ok()?;
        if !t.pass_max.is_finite()
            || !t.warn_max.is_finite()
            || t.pass_max < 0.
            || t.warn_max < t.pass_max
        {
            return None;
        }
    }
    Some(s)
}

fn apply() {
    let Some(settings) = state().with_untracked(|s| parse(s.settings.clone(), &s.draft)) else {
        error(nsh_core::t!("quality.invalid"));
        return;
    };
    state().update(|s| s.settings = settings);
    go(Page::Home);
}
fn field(index: usize) -> impl IntoElement {
    text_field()
        .w(px(78.))
        .value(move || state().with(|s| s.draft.get(index).cloned().unwrap_or_default()))
        .on_change(move |v: &str| {
            state().update(|s| {
                if let Some(value) = s.draft.get_mut(index) {
                    *value = v.into()
                }
            })
        })
}

pub(super) fn body() -> impl IntoElement {
    let mut content = column().child(heading("quality.settings"));
    for (i, key) in [
        "quality.swipes",
        "quality.seconds",
        "quality.budget",
        "quality.density",
    ]
    .into_iter()
    .enumerate()
    {
        content = content.child(
            row()
                .justify_between()
                .child(text(tr(key)).text_size(px(12.)))
                .child(field(i)),
        );
    }
    content = content.child(hint("quality.limits"));
    for (i, threshold) in state()
        .with_untracked(|s| s.settings.thresholds.clone())
        .iter()
        .enumerate()
    {
        content = content.child(
            row()
                .justify_between()
                .child(text(tr(results::rule_key(threshold.rule))).text_size(px(12.)))
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(field(4 + i * 2))
                        .child(field(5 + i * 2)),
                ),
        );
    }
    content.child(
        row()
            .child(secondary_button(tr("quality.defaults"), || {
                state().update(|s| s.draft = fields(&QualitySettings::default()))
            }))
            .child(primary_icon_button(
                Lucide::Check,
                tr("quality.apply"),
                apply,
            )),
    )
}

#[test]
fn empty_and_reversed_limits_cannot_replace_saved_settings() {
    let original = QualitySettings::default();
    let mut draft = fields(&original);
    assert!(parse(original.clone(), &draft).is_some());
    draft[4] = "3000".into();
    assert!(parse(original.clone(), &draft).is_none());
    draft[4] = String::new();
    assert!(parse(original, &draft).is_none());
}
