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

fn dismiss() {
    go(Page::Home);
}

fn apply(close: bool) {
    let Some(settings) = state().with_untracked(|s| parse(s.settings.clone(), &s.draft)) else {
        error(nsh_core::t!("quality.invalid"));
        return;
    };
    state().update(|s| {
        s.settings = settings;
        s.error = None;
    });
    if close {
        dismiss();
    }
}
fn field(index: usize, name: &'static str, limit: Option<&'static str>) -> impl IntoElement {
    text_field()
        .w(px(78.))
        .test_id(&format!("quality-setting-{index}"))
        .label(move || match limit {
            Some(key) => format!("{} · {}", tr(name)(), tr(key)()).into(),
            None => tr(name)(),
        })
        .submit_behavior(SubmitBehavior::Submit)
        .on_submit(|_: &str| apply(true))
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
    crate::modals::dismiss_on_escape(dismiss);
    let mut content = column().p_2().bg(|| theme().card).rounded(px(6.)).child(
        row()
            .justify_between()
            .child(heading("quality.settings"))
            .child(
                icon_button(Lucide::X, tr("tab_menu.close"), || false, dismiss)
                    .test_id("quality-close-settings"),
            ),
    );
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
                .child(field(i, key, None)),
        );
    }
    content = content.child(hint("quality.limits")).child(
        row()
            .justify_end()
            .child(text(tr("quality.pass")).w(px(78.)).text_size(px(12.)))
            .child(text(tr("quality.warn")).w(px(78.)).text_size(px(12.))),
    );
    for (i, threshold) in state()
        .with_untracked(|s| s.settings.thresholds.clone())
        .iter()
        .enumerate()
    {
        let key = results::rule_key(threshold.rule);
        content = content.child(
            row()
                .justify_between()
                .child(text(tr(key)).text_size(px(12.)).flex_1().min_w(px(0.)))
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(field(4 + i * 2, key, Some("quality.pass")))
                        .child(field(5 + i * 2, key, Some("quality.warn"))),
                ),
        );
    }
    content.child(
        row()
            .justify_end()
            .child(secondary_button(tr("quality.defaults"), || {
                state().update(|s| {
                    s.draft = fields(&QualitySettings::default());
                    s.error = None;
                })
            }))
            .child(secondary_button(tr("modals.cancel"), dismiss))
            .child(
                secondary_button(tr("quality.apply"), || apply(false))
                    .disabled(|| state().with(|s| s.draft == fields(&s.settings))),
            )
            .child(primary_icon_button(Lucide::Check, tr("modals.ok"), || {
                apply(true)
            })),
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
