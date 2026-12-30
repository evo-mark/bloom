//! The settings pages' building blocks: rows, selects, switches, sliders,
//! text fields and expanding sections.

use super::*;

/// A one-line text field (as in "Never remember items matching"): `hint`
/// shows while it's empty; key presses go to `on_key`.
pub(super) fn text_field(
    id: &'static str,
    focus: &FocusHandle,
    text: &str,
    hint: Cow<'static, str>,
    focused: bool,
    on_key: impl Fn(&mut PlayerView, &KeyDownEvent, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let caret = || div().flex_none().w(px(2.)).h(px(16.)).bg(colors().text);
    let to_focus = focus.clone();
    div()
        .id(id)
        .key_context("TextInput")
        .track_focus(&focus.clone().tab_stop(true))
        .text_input(
            SharedString::from(hint.clone()),
            SharedString::from(text.to_string()),
        )
        .focus_visible(|s| s.border_color(colors().highlight))
        .flex_1()
        .min_w(px(0.))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().field)
        .border_1()
        .border_color(if focused {
            colors().highlight
        } else {
            colors().border
        })
        .hover(|s| s.border_color(colors().highlight))
        .cursor_text()
        .on_click(move |_, window, cx| window.focus(&to_focus, cx))
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, _, cx| on_key(view, ev, cx)))
        .map(|d| {
            if text.is_empty() {
                d.when(focused, |d| d.child(caret()))
                    .child(div().truncate().text_color(colors().muted).child(hint))
            } else {
                d.child(div().min_w(px(0.)).truncate().child(text.to_string()))
                    .when(focused, |d| d.child(caret().ml(px(1.))))
            }
        })
}

/// The "Add" button beside a [`text_field`] (or `label` for another add).
pub(super) fn add_button(
    id: &'static str,
    label: Cow<'static, str>,
    on_add: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px_4()
        .flex()
        .items_center()
        .rounded_md()
        .bg(colors().accent)
        .text_color(colors().on_accent)
        .cursor_pointer()
        .hover(|s| s.bg(colors().accent_hover))
        .child(label)
        .on_click(cx.listener(move |view, _, _, cx| on_add(view, cx)))
}

pub(super) fn multi_select(
    id: &'static str,
    width: f32,
    label: SharedString,
    options: &[(SharedString, String, bool)],
    open: bool,
    on_toggle: fn(&mut PlayerView, &str, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let button = div()
        .id(id)
        .w(px(width))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(if open {
            colors().highlight
        } else {
            colors().border
        })
        .bg(colors().field)
        .cursor_pointer()
        .hover(|s| s.border_color(colors().highlight))
        .gap_2()
        .role(gpui::Role::ComboBox)
        .aria_value(label.clone())
        .aria_expanded(open)
        .tab_stop_ringed()
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_select(id, cx)));

    let list = open.then(|| {
        let items = options
            .iter()
            .enumerate()
            .map(|(i, (label, value, on))| {
                let value = value.clone();
                div()
                    .id(("multi-select-option", i))
                    .checkbox(label.clone(), *on)
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(colors().hover))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(if *on {
                                colors().highlight
                            } else {
                                colors().border
                            })
                            .when(*on, |d| {
                                d.bg(colors().accent)
                                    .text_color(colors().on_accent)
                                    .text_xs()
                                    .child("✓")
                            }),
                    )
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label.clone()))
                    .on_click(cx.listener(move |view, _, _, cx| on_toggle(view, &value, cx)))
            })
            .collect::<Vec<_>>();
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id("multi-select-options")
                        .track_focus(&Scopes::scope("multi-select-options".into(), cx))
                        .role(gpui::Role::List)
                        .occlude()
                        .min_w(px(width))
                        .max_w(px(SELECT_LIST_MAX_W.max(width)))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p_1()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .bg(colors().surface)
                        .border_1()
                        .border_color(colors().border)
                        .shadow_lg()
                        .text_color(colors().text)
                        .children(items)
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| view.close_select(cx)))
                        .inertial(ScrollArea::SettingsOptions, cx),
                ),
        )
        .with_priority(1)
    });

    div()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(list)
        .into_any_element()
}

/// A setting with its title (and an "i" explaining it) on the left and its
/// control on the right.
/// `id` is a stable name for the row's elements; `title` and `info` are
/// shown.
pub(super) fn setting_row(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    control: impl IntoElement,
) -> impl IntoElement {
    setting_row_with_detail(id, title, info, None, control)
}

/// [`setting_row`] with a line under the title (e.g. the current value).
pub(super) fn setting_row_with_detail(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
    detail: Option<AnyElement>,
    control: impl IntoElement,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("row-{id}")))
        // Names the control in it, for screen readers.
        .role(gpui::Role::Group)
        .aria_label(SharedString::from(title.clone()))
        .aria_description(SharedString::from(info.clone()))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap_6()
        .p_3()
        .child(
            // Takes the remaining width and may shrink below its text's
            // natural width, so the detail wraps instead of overflowing.
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(title_with_info(id, title, info))
                .children(detail.map(|d| div().text_sm().text_color(colors().muted).child(d))),
        )
        .child(div().flex_none().child(control))
}

const SELECT_W: f32 = 150.;
/// The widest a drop-down's option list grows to fit its options.
const SELECT_LIST_MAX_W: f32 = 640.0;
/// The tallest a drop-down's option list grows before it scrolls.
const SELECT_LIST_MAX_H: f32 = 320.0;
pub(super) const WIDE_SELECT_W: f32 = 260.;
/// Fits "English (British)" and similar language names.
pub(super) const LANGUAGE_SELECT_W: f32 = 200.;

/// A drop-down select. The option list is drawn above everything else and
/// closes on an outside click or Esc.
pub(super) fn select<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(L, T)],
    current: T,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    select_sized(id, SELECT_W, options, current, open, on_pick, cx)
}

pub(in crate::ui) fn select_sized<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    width: f32,
    options: &[(L, T)],
    current: T,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let label: SharedString = options
        .iter()
        .find(|(_, v)| *v == current)
        .map_or_else(SharedString::default, |(l, _)| l.clone().into());
    labelled_select(id, width, label, options, Some(current), open, on_pick, cx)
}

/// A drop-down whose button says `label` whatever's picked (e.g. "Add
/// language"), ticking `current` in the list if it's given.
#[allow(clippy::too_many_arguments)]
pub(super) fn labelled_select<L: Into<SharedString> + Clone, T: Copy + PartialEq + 'static>(
    id: &'static str,
    width: f32,
    label: SharedString,
    options: &[(L, T)],
    current: Option<T>,
    open: bool,
    on_pick: impl Fn(&mut PlayerView, T, &mut Context<PlayerView>) + Clone + 'static,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let button = div()
        .id(id)
        .w(px(width))
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(if open {
            colors().highlight
        } else {
            colors().border
        })
        .bg(colors().field)
        .cursor_pointer()
        .hover(|s| s.border_color(colors().highlight))
        .gap_2()
        .role(gpui::Role::ComboBox)
        .aria_value(label.clone())
        .aria_expanded(open)
        .tab_stop_ringed()
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .child(div().text_color(colors().muted).child("▾"))
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_select(id, cx)));

    let list = (open).then(|| {
        let items = options
            .iter()
            .enumerate()
            .map(|(i, (label, value))| {
                let (label, value): (SharedString, T) = (label.clone().into(), *value);
                let on_pick = on_pick.clone();
                let selected = current == Some(value);
                div()
                    .id(("select-option", i))
                    .option(label.clone(), selected)
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(colors().hover))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .when(selected, |d| {
                        d.child(div().text_color(colors().highlight).child("✓"))
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.close_select(cx);
                        on_pick(view, value, cx);
                    }))
            })
            .collect::<Vec<_>>();
        deferred(
            anchored()
                .offset(point(px(0.), px(4.)))
                .snap_to_window()
                .child(
                    div()
                        .id("select-options")
                        // Takes the focus as it opens; Tab keeps to it.
                        .track_focus(&Scopes::scope("select-options".into(), cx))
                        .role(gpui::Role::ListBox)
                        .occlude()
                        // As wide as the longest option (e.g. a long sound
                        // device name), within reason.
                        .min_w(px(width))
                        .max_w(px(SELECT_LIST_MAX_W.max(width)))
                        // Long lists (fonts, languages) scroll.
                        .max_h(px(SELECT_LIST_MAX_H))
                        .overflow_y_scroll()
                        .p_1()
                        .flex()
                        .flex_col()
                        .rounded_md()
                        .bg(colors().surface)
                        .border_1()
                        .border_color(colors().border)
                        .shadow_lg()
                        .text_color(colors().text)
                        .children(items)
                        .on_mouse_down_out(cx.listener(|view, _, _, cx| view.close_select(cx)))
                        .inertial(ScrollArea::SettingsOptions, cx),
                ),
        )
        .with_priority(1)
    });

    // Column layout puts the anchored list just below the button, its
    // right edge lined up with the button's: lists wider than the button
    // grow leftwards, into the dialog rather than out of it.
    div()
        .flex()
        .flex_col()
        .items_end()
        .child(button)
        .children(list)
        .into_any_element()
}

/// A setting's title followed by its "i" tooltip.
pub(super) fn title_with_info(
    id: &'static str,
    title: Cow<'static, str>,
    info: Cow<'static, str>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(title)
        .child(info_icon(SharedString::from(format!("info-{id}")), info))
}

/// Heading over a group of settings on a page.
pub(super) fn section_heading(title: Cow<'static, str>) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("heading-{title}")))
        .heading(SharedString::from(title.to_string()), 2)
        .mx_3()
        .pb_1()
        .border_b_1()
        .border_color(colors().border)
        .text_sm()
        .text_color(colors().highlight)
        .child(title)
}

/// Switch track and knob sizes.
const SWITCH_W: f32 = 36.;
const SWITCH_H: f32 = 20.;
const SWITCH_KNOB: f32 = 14.;

/// On/off switch: an accent-coloured track with the knob on the right when
/// on, a plain track with it on the left when off. Clicking flips it.
pub(in crate::ui) fn switch(
    id: &'static str,
    on: bool,
    on_change: fn(&mut PlayerView, bool, &mut Context<PlayerView>),
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let inset = (SWITCH_H - SWITCH_KNOB) / 2.;
    div()
        .id(id)
        .role(gpui::Role::Switch)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .tab_stop_ringed()
        .flex_none()
        .relative()
        .w(px(SWITCH_W))
        .h(px(SWITCH_H))
        .rounded_full()
        .cursor_pointer()
        .bg(if on {
            colors().accent
        } else {
            colors().control
        })
        .border_1()
        .border_color(if on { colors().accent } else { colors().border })
        .hover(|s| s.border_color(colors().highlight))
        .child(
            div()
                .absolute()
                .top(px(inset - 1.))
                .when(on, |d| d.right(px(inset - 1.)))
                .when(!on, |d| d.left(px(inset - 1.)))
                .size(px(SWITCH_KNOB))
                .rounded_full()
                .bg(colors().knob)
                .shadow_sm(),
        )
        .on_click(cx.listener(move |view, _, _, cx| on_change(view, !on, cx)))
}

/// How long the "Advanced Options" panel takes to open or close.
pub(in crate::ui) const ADVANCED_ANIMATION: Duration = Duration::from_millis(220);
/// How far the content slides while it fades in or out.
const ADVANCED_SLIDE: f32 = 8.0;

/// Whether a page's "Advanced Options" are expanded, and the opening or
/// closing animation to play (bumped `generation` per toggle; `None` when
/// settled).
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::ui) struct Advanced {
    pub open: bool,
    pub animation: Option<u32>,
}

/// Full-width "Advanced Options" section at the bottom of a page: a header
/// with a chevron that expands to show `rows`, fading and sliding in.
/// See [`expansion_panel`].
pub(super) fn advanced_panel(
    id: &'static str,
    state: Advanced,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    expansion_panel(id, t!("settings.advanced"), state, rows, cx)
}

/// A full-width section that expands to show `rows` when its header
/// (`title` and a chevron) is clicked. Each page has one, its state being
/// [`Advanced`].
pub(super) fn expansion_panel(
    id: &'static str,
    title: Cow<'static, str>,
    state: Advanced,
    rows: Vec<AnyElement>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let group: SharedString = format!("{id}-header").into();
    // Rotation of the chevron (0 = down, 1 = up) and the content's
    // visibility, for animation progress `t`.
    let open = state.open;
    let shown = move |t: f32| if open { t } else { 1.0 - t };
    let animation = || Animation::new(ADVANCED_ANIMATION).with_easing(ease_out_quint());

    let chevron = |shown: f32| {
        svg()
            .path("icons/chevron-down.svg")
            .flex_none()
            .size(px(16.))
            .text_color(colors().muted)
            .group_hover(group.clone(), |s| s.text_color(colors().highlight))
            // Turns to point up as the panel opens.
            .with_transformation(Transformation::rotate(radians(
                std::f32::consts::PI * shown,
            )))
    };
    let chevron = match state.animation {
        Some(generation) => chevron(shown(0.0))
            .with_animation(
                ElementId::NamedInteger(format!("{id}-chevron").into(), generation as u64),
                animation(),
                move |el, t| {
                    el.with_transformation(Transformation::rotate(radians(
                        std::f32::consts::PI * shown(t),
                    )))
                },
            )
            .into_any_element(),
        None => chevron(if open { 1.0 } else { 0.0 }).into_any_element(),
    };

    let header = div()
        .id(id)
        .group(group.clone())
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .cursor_pointer()
        .bg(colors().hover)
        .child(
            div()
                .flex_1()
                .group_hover(group.clone(), |s| s.text_color(colors().highlight))
                .child(title),
        )
        .child(chevron)
        .on_click(cx.listener(|view, _, _, cx| view.toggle_advanced(cx)));

    // While closing, the content stays until its fade-out finishes.
    let body = (open || state.animation.is_some()).then(|| {
        let body = |shown: f32| {
            div()
                .relative()
                .top(px(-ADVANCED_SLIDE * (1.0 - shown)))
                .opacity(shown)
                .border_t_1()
                .border_color(colors().border)
        };
        match state.animation {
            Some(generation) => body(shown(0.0))
                .children(rows)
                .with_animation(
                    ElementId::NamedInteger(format!("{id}-body").into(), generation as u64),
                    animation(),
                    move |el, t| {
                        let v = shown(t);
                        el.top(px(-ADVANCED_SLIDE * (1.0 - v))).opacity(v)
                    },
                )
                .into_any_element(),
            None => body(1.0).children(rows).into_any_element(),
        }
    });

    div()
        .w_full()
        // Full height in the page's column, which then scrolls: as it clips
        // (`overflow_hidden`), flex would otherwise squeeze it to fit,
        // cutting off its last rows.
        .flex_none()
        .flex()
        .flex_col()
        .mt_2()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(colors().border)
        .child(header)
        .children(body)
}

/// Where each settings slider was last drawn, by id (for mapping drags).
pub(in crate::ui) type SliderBounds = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

/// A settings slider being dragged: which one, and how a position along it
/// (0..=1) changes the config.
#[derive(Clone, Copy)]
pub(in crate::ui) struct SliderDrag {
    pub id: &'static str,
    pub apply: fn(&mut Config, f32),
}

const SLIDER_W: f32 = 160.;
pub(super) const SLIDER_KNOB: f32 = 14.;

/// How far one press of an arrow key (or a screen reader's step) moves a
/// slider.
const SLIDER_STEP: f32 = 0.05;

/// A slider's role and value for screen readers, and its keys: arrows (and
/// a screen reader's increment and decrement) step it.
pub(super) fn keyboard_slider(
    d: Stateful<Div>,
    drag: SliderDrag,
    fraction: f32,
    spoken: SharedString,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let step = |by: f32, cx: &mut Context<PlayerView>| {
        let player = cx.entity().downgrade();
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = player.update(cx, |view, cx| view.set_slider(drag, fraction + by, cx));
        }
    };
    d.role(gpui::Role::Slider)
        .aria_numeric_value(f64::from((fraction * 100.0).round()))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(100.0)
        .aria_value(spoken)
        .tab_stop_ringed()
        .on_a11y_action(gpui::AccessibleAction::Increment, step(SLIDER_STEP, cx))
        .on_a11y_action(gpui::AccessibleAction::Decrement, step(-SLIDER_STEP, cx))
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, _, cx| {
            let by = match ev.keystroke.key.as_str() {
                "right" | "up" => SLIDER_STEP,
                "left" | "down" => -SLIDER_STEP,
                "home" => -1.0,
                "end" => 1.0,
                _ => return,
            };
            view.set_slider(drag, fraction + by, cx);
            cx.stop_propagation();
        }))
}

/// Horizontal slider at `fraction` (0..=1) with its value shown beside it.
/// Press anywhere on it and drag; the panel follows the drag.
pub(super) fn slider(
    drag: SliderDrag,
    fraction: f32,
    value: Cow<'static, str>,
    bounds: &SliderBounds,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let fraction = fraction.clamp(0.0, 1.0);
    let group: SharedString = format!("{}-slider", drag.id).into();
    let bounds = bounds.clone();
    let track = div()
        .id(drag.id)
        .map(|d| keyboard_slider(d, drag, fraction, SharedString::from(value.clone()), cx))
        .group(group.clone())
        .relative()
        .w(px(SLIDER_W))
        .h(px(20.))
        .flex_none()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                view.begin_slider_drag(drag, ev.position, cx);
            }),
        )
        // Records where the slider is on screen, for mapping drags.
        .child(
            canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(drag.id, b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(4.))
                .rounded_full()
                .bg(colors().control),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(8.))
                .h(px(4.))
                .w(gpui::relative(fraction))
                .rounded_full()
                .bg(colors().accent),
        )
        .child(
            div()
                .absolute()
                .left(gpui::relative(fraction))
                .top(px(10. - SLIDER_KNOB / 2.))
                .ml(px(-SLIDER_KNOB / 2.))
                .size(px(SLIDER_KNOB))
                .rounded_full()
                .bg(colors().knob)
                .border_1()
                .border_color(colors().border)
                .shadow_sm()
                .group_hover(group, |s| s.border_2().border_color(colors().highlight)),
        );
    div().flex().items_center().gap_3().child(track).child(
        div()
            .w(px(40.))
            .flex_none()
            .text_sm()
            .text_color(colors().muted)
            .child(value),
    )
}
