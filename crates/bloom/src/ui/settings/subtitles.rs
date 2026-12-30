//! Settings → Subtitles.

use super::*;

/// Settings → Subtitles: which subtitles show, and how text subtitles look.
pub(super) fn page(
    d: Stateful<Div>,
    model: &PanelModel<'_>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let &PanelModel {
        config,
        subtitle_font,
        subtitle_font_focused,
        open_select,
        advanced,
        slider_bounds,
        ..
    } = model;
    let s = &config.subtitles;
    d.child(section_heading(t!("settings.subtitles_choosing")))
        .child(subtitle_languages(
            config,
            open_select == Some(SUBTITLE_LANGUAGE),
            cx,
        ))
        .child(setting_row(
            "subtitles-show",
            t!("settings.subtitles_show"),
            t!("settings.subtitles_show_info"),
            switch(
                "subtitles-show-switch",
                s.show_by_default,
                |view, on, cx| view.update_config(|c| c.subtitles.show_by_default = on, cx),
                cx,
            ),
        ))
        .child(section_heading(t!("settings.subtitles_style")))
        .child(
            div()
                .px_3()
                .text_sm()
                .text_color(colors().muted)
                .child(t!("settings.subtitles_style_note")),
        )
        .child(div().p_3().child(crate::ui::subtitle_text::preview(
            &t!("settings.subtitles_preview"),
            s,
            colors().subtitle_preview,
            colors().subtitle_preview_alt,
        )))
        .child(setting_row(
            "subtitles-font",
            t!("settings.subtitles_font"),
            t!("settings.subtitles_font_info"),
            font_field(
                s.font.as_deref(),
                (subtitle_font, subtitle_font_focused),
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-size",
            t!("settings.subtitles_size"),
            t!("settings.subtitles_size_info"),
            slider(
                SliderDrag {
                    id: "subtitles-size",
                    apply: |c, f| c.subtitles.size = in_range(SUBTITLE_SIZE, 5, f),
                },
                fraction_of(SUBTITLE_SIZE, s.size),
                t!("settings.percent", n = s.size),
                slider_bounds,
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-colour",
            t!("settings.subtitles_colour"),
            t!("settings.subtitles_colour_info"),
            swatches(
                "subtitles-colour",
                &s.colour,
                |c, hex| c.subtitles.colour = hex,
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-outline",
            t!("settings.subtitles_outline"),
            t!("settings.subtitles_outline_info"),
            select(
                SUBTITLE_OUTLINE,
                &Outline::ALL.map(|v| (outline_label(v), v)),
                s.outline,
                open_select == Some(SUBTITLE_OUTLINE),
                |view, v, cx| view.update_config(|c| c.subtitles.outline = v, cx),
                cx,
            ),
        ))
        .when(s.outline != Outline::None || s.shadow, |d| {
            d.child(setting_row(
                "subtitles-outline-colour",
                t!("settings.subtitles_outline_colour"),
                t!("settings.subtitles_outline_colour_info"),
                swatches(
                    "subtitles-outline-colour",
                    &s.outline_colour,
                    |c, hex| c.subtitles.outline_colour = hex,
                    cx,
                ),
            ))
        })
        .child(setting_row(
            "subtitles-shadow",
            t!("settings.subtitles_shadow"),
            t!("settings.subtitles_shadow_info"),
            switch(
                "subtitles-shadow-switch",
                s.shadow,
                |view, on, cx| view.update_config(|c| c.subtitles.shadow = on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-background",
            t!("settings.subtitles_background"),
            t!("settings.subtitles_background_info"),
            switch(
                "subtitles-background-switch",
                s.background,
                |view, on, cx| view.update_config(|c| c.subtitles.background = on, cx),
                cx,
            ),
        ))
        .child(setting_row(
            "subtitles-position",
            t!("settings.subtitles_position"),
            t!("settings.subtitles_position_info"),
            slider(
                SliderDrag {
                    id: "subtitles-position",
                    apply: |c, f| c.subtitles.position = in_range(SUBTITLE_POSITION, 1, f),
                },
                fraction_of(SUBTITLE_POSITION, s.position),
                t!("settings.percent", n = s.position),
                slider_bounds,
                cx,
            ),
        ))
        .child(advanced_panel(
            "subtitles-advanced",
            advanced,
            vec![
                setting_row(
                    "subtitles-forced",
                    t!("settings.subtitles_forced"),
                    t!("settings.subtitles_forced_info"),
                    switch(
                        "subtitles-forced-switch",
                        s.forced,
                        |view, on, cx| view.update_config(|c| c.subtitles.forced = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-find-files",
                    t!("settings.subtitles_find_files"),
                    t!("settings.subtitles_find_files_info"),
                    switch(
                        "subtitles-find-files-switch",
                        s.find_files,
                        |view, on, cx| view.update_config(|c| c.subtitles.find_files = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-encoding",
                    t!("settings.subtitles_encoding"),
                    t!("settings.subtitles_encoding_info"),
                    select_sized(
                        SUBTITLE_ENCODING,
                        WIDE_SELECT_W,
                        &SubtitleEncoding::ALL.map(|v| (encoding_label(v), v)),
                        s.encoding,
                        open_select == Some(SUBTITLE_ENCODING),
                        |view, v, cx| view.update_config(|c| c.subtitles.encoding = v, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-bold",
                    t!("settings.subtitles_bold"),
                    t!("settings.subtitles_bold_info"),
                    switch(
                        "subtitles-bold-switch",
                        s.bold,
                        |view, on, cx| view.update_config(|c| c.subtitles.bold = on, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-alignment",
                    t!("settings.subtitles_alignment"),
                    t!("settings.subtitles_alignment_info"),
                    select(
                        SUBTITLE_ALIGNMENT,
                        &Alignment::ALL.map(|v| (alignment_label(v), v)),
                        s.alignment,
                        open_select == Some(SUBTITLE_ALIGNMENT),
                        |view, v, cx| view.update_config(|c| c.subtitles.alignment = v, cx),
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-background-colour",
                    t!("settings.subtitles_background_colour"),
                    t!("settings.subtitles_background_colour_info"),
                    swatches(
                        "subtitles-background-colour",
                        &s.background_colour,
                        |c, hex| c.subtitles.background_colour = hex,
                        cx,
                    ),
                )
                .into_any_element(),
                setting_row(
                    "subtitles-background-opacity",
                    t!("settings.subtitles_background_opacity"),
                    t!("settings.subtitles_background_opacity_info"),
                    slider(
                        SliderDrag {
                            id: "subtitles-background-opacity",
                            apply: |c, f| c.subtitles.background_opacity = in_range(0..=100, 5, f),
                        },
                        s.background_opacity as f32 / 100.0,
                        t!("settings.percent", n = s.background_opacity),
                        slider_bounds,
                        cx,
                    ),
                )
                .into_any_element(),
            ],
            cx,
        ))
}

/// A slider position (0..=1) as a value in `range`, to the nearest `step`.
fn in_range(range: std::ops::RangeInclusive<u32>, step: u32, fraction: f32) -> u32 {
    let (lo, hi) = (*range.start() as f32, *range.end() as f32);
    let value = lo + fraction.clamp(0.0, 1.0) * (hi - lo);
    let step = step.max(1) as f32;
    ((value / step).round() * step).clamp(lo, hi) as u32
}

/// Where `value` sits in `range`, 0..=1.
fn fraction_of(range: std::ops::RangeInclusive<u32>, value: u32) -> f32 {
    let (lo, hi) = (*range.start(), *range.end());
    (value.clamp(lo, hi) - lo) as f32 / (hi - lo).max(1) as f32
}

/// Languages offered for subtitles (ISO 639-3): those discs and files
/// most often carry.
const SUBTITLE_LANGUAGES: [&str; 46] = [
    "ara", "bul", "cat", "ces", "cym", "dan", "deu", "ell", "eng", "est", "eus", "fas", "fil",
    "fin", "fra", "gle", "glg", "heb", "hin", "hrv", "hun", "ind", "isl", "ita", "jpn", "kor",
    "lav", "lit", "msa", "nld", "nor", "pol", "por", "ron", "rus", "slk", "slv", "spa", "srp",
    "swe", "tam", "tel", "tha", "tur", "ukr", "vie",
];

/// "Preferred languages": the subtitle languages wanted, most wanted
/// first, each to move up or remove, and a drop-down to add another. With
/// none chosen, the system's language.
fn subtitle_languages(
    config: &Config,
    open: bool,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    use crate::ui::media_menu::language_name;
    let chosen = &config.subtitles.languages;
    let mut options: Vec<(SharedString, &'static str)> = SUBTITLE_LANGUAGES
        .iter()
        // Chinese: a disc's tracks say "zho" (or "chi").
        .chain(&["zho"])
        .filter(|code| !chosen.iter().any(|c| c == *code))
        .map(|&code| (language_name(code).into(), code))
        .collect();
    options.sort_by(|a, b| a.0.cmp(&b.0));
    let add = labelled_select(
        SUBTITLE_LANGUAGE,
        LANGUAGE_SELECT_W,
        t!("settings.subtitles_add_language").into(),
        &options,
        None,
        open,
        |view, code: &'static str, cx| {
            view.update_config(
                |c| {
                    let languages = &mut c.subtitles.languages;
                    // The system's language was the one wanted till now:
                    // it stays first.
                    if languages.is_empty() {
                        let system = bloom_engine::languages::system();
                        if system != code {
                            languages.push(system.to_string());
                        }
                    }
                    languages.push(code.to_string());
                },
                cx,
            )
        },
        cx,
    );
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(title_with_info(
            "subtitle-languages",
            t!("settings.subtitles_languages"),
            t!("settings.subtitles_languages_info"),
        ))
        .child(add);

    let row = |i: usize| {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .when(i > 0, |d| d.border_t_1().border_color(colors().border))
    };
    let rows: Vec<AnyElement> = if chosen.is_empty() {
        vec![
            row(0)
                .child(div().flex_1().text_sm().child(t!(
                    "settings.subtitles_system_language",
                    name = language_name(bloom_engine::languages::system())
                )))
                .into_any_element(),
        ]
    } else {
        chosen
            .iter()
            .enumerate()
            .map(|(i, code)| {
                row(i)
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .text_sm()
                            .text_color(colors().muted)
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_sm()
                            .child(language_name(code)),
                    )
                    .when(i > 0, |d| {
                        d.child(
                            text_button(("subtitle-language-up", i), t!("settings.move_up"))
                                .text_sm()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.update_config(|c| c.subtitles.languages.swap(i - 1, i), cx)
                                })),
                        )
                    })
                    .child(
                        text_button(("subtitle-language-remove", i), t!("common.remove"))
                            .text_sm()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.update_config(
                                    |c| {
                                        if i < c.subtitles.languages.len() {
                                            c.subtitles.languages.remove(i);
                                        }
                                    },
                                    cx,
                                )
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    };
    div().flex().flex_col().gap_2().p_3().child(header).child(
        div()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(colors().border)
            .children(rows),
    )
}

/// Width of the subtitle font drop-down.
const FONT_SELECT_W: f32 = 220.;

/// The subtitle font: an [`autocomplete`] field over "Default" (the
/// interface's font) and every installed font, gathered when it opens.
fn font_field(
    current: Option<&str>,
    (state, focused): (&AutocompleteState, bool),
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let default = t!("settings.subtitles_font_default");
    autocomplete(
        Autocomplete {
            id: "subtitles-font-field",
            width: FONT_SELECT_W,
            value: current.map_or_else(|| default.clone().into(), |f| f.to_string().into()),
            placeholder: t!("settings.subtitles_font_search").into(),
            state: |view| &mut view.subtitle_font,
            on_open: |view, cx| view.open_subtitle_font(cx),
            on_pick: |view, index, cx| view.pick_subtitle_font(index, cx),
        },
        state,
        focused,
        cx,
    )
}

/// Colours offered for subtitle text, outlines and boxes (`#rrggbb`, and
/// the name's translation key).
const SWATCHES: [(&str, &str); 9] = [
    ("#ffffff", "settings.colour.white"),
    ("#ffff00", "settings.colour.yellow"),
    ("#00ffff", "settings.colour.cyan"),
    ("#00ff00", "settings.colour.green"),
    ("#ff00ff", "settings.colour.magenta"),
    ("#ff0000", "settings.colour.red"),
    ("#0080ff", "settings.colour.blue"),
    ("#808080", "settings.colour.grey"),
    ("#000000", "settings.colour.black"),
];
const SWATCH: f32 = 20.;

/// A row of colour swatches, `current` ringed; picking one sets it with
/// `set`.
fn swatches(
    id: &'static str,
    current: &str,
    set: fn(&mut Config, String),
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .children(SWATCHES.iter().enumerate().map(|(i, &(hex, name))| {
            let selected = current.trim().eq_ignore_ascii_case(hex);
            let colour = crate::ui::subtitle_text::colour(hex, gpui::black());
            div()
                .id((id, i))
                .size(px(SWATCH))
                .flex_none()
                .rounded_full()
                .cursor_pointer()
                .bg(colour)
                .border_1()
                .border_color(colors().border)
                .when(selected, |d| d.border_2().border_color(colors().highlight))
                .hover(|s| s.border_color(colors().highlight))
                .tooltip(tooltip(t!(name)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.update_config(|c| set(c, hex.to_string()), cx)
                }))
        }))
}

fn outline_label(value: Outline) -> Cow<'static, str> {
    match value {
        Outline::None => t!("settings.outline.none"),
        Outline::Thin => t!("settings.outline.thin"),
        Outline::Normal => t!("settings.outline.normal"),
        Outline::Thick => t!("settings.outline.thick"),
    }
}

fn alignment_label(value: Alignment) -> Cow<'static, str> {
    match value {
        Alignment::Left => t!("settings.alignment.left"),
        Alignment::Centre => t!("settings.alignment.centre"),
        Alignment::Right => t!("settings.alignment.right"),
    }
}

fn encoding_label(value: SubtitleEncoding) -> Cow<'static, str> {
    use SubtitleEncoding as E;
    match value {
        E::Auto => t!("settings.encoding.auto"),
        E::Utf8 => t!("settings.encoding.utf8"),
        E::Windows1252 => t!("settings.encoding.western"),
        E::Windows1250 => t!("settings.encoding.central_european"),
        E::Windows1251 => t!("settings.encoding.cyrillic", name = "Windows-1251"),
        E::Koi8R => t!("settings.encoding.cyrillic", name = "KOI8-R"),
        E::Windows1253 => t!("settings.encoding.greek"),
        E::Windows1254 => t!("settings.encoding.turkish"),
        E::Windows1255 => t!("settings.encoding.hebrew"),
        E::Windows1256 => t!("settings.encoding.arabic"),
        E::Windows1257 => t!("settings.encoding.baltic"),
        E::Windows874 => t!("settings.encoding.thai"),
        E::Gbk => t!("settings.encoding.chinese_simplified"),
        E::Big5 => t!("settings.encoding.chinese_traditional"),
        E::ShiftJis => t!("settings.encoding.japanese"),
        E::EucKr => t!("settings.encoding.korean"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_snap_to_steps() {
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 0.0), 50);
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 1.0), 200);
        assert_eq!(in_range(SUBTITLE_SIZE, 5, 1.0 / 3.0), 100);
        assert_eq!(in_range(0..=100, 5, 0.66), 65);
        assert!((fraction_of(SUBTITLE_SIZE, 100) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(fraction_of(SUBTITLE_POSITION, 500), 1.0);
    }

    #[test]
    fn offered_languages_have_names() {
        for code in SUBTITLE_LANGUAGES {
            assert!(
                isolang::Language::from_639_3(code).is_some(),
                "{code} isn't a language"
            );
        }
    }

    #[test]
    fn swatches_are_colours() {
        for (hex, _) in SWATCHES {
            assert!(gpui::Rgba::try_from(hex).is_ok(), "{hex}");
        }
    }
}
