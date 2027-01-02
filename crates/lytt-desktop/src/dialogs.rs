//! Small shared dialogs.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;

#[derive(Clone, Copy)]
pub(crate) enum Confirmation {
    Remove(&'static str),
    Allow,
}

/// Ask before deleting data or granting storage access.
pub fn confirm(
    window: &mut Window,
    cx: &mut App,
    title: &'static str,
    subject: impl Into<SharedString>,
    note: impl Into<SharedString>,
    action: Confirmation,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let subject: SharedString = subject.into();
    let note: SharedString = note.into();
    let on_confirm = Rc::new(on_confirm);
    // The builder can run more than once, so it only clones what it needs.
    window.open_dialog(cx, move |dialog, _, cx| {
        let on_confirm = on_confirm.clone();
        let button = Button::new("confirm-ok").cursor_pointer();
        let button = match action {
            Confirmation::Allow => button.primary().label("Allow"),
            Confirmation::Remove(label) => button.danger().label(label),
        };
        dialog.title(title).w(px(440.)).child(
            v_flex()
                .gap_5()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(div().text_sm().child(subject.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(note.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("confirm-cancel")
                                .cursor_pointer()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(button.on_click(move |_, window, cx| {
                            on_confirm(window, cx);
                            window.close_dialog(cx);
                        })),
                ),
        )
    });
}

/// Ask the user for a short name (creating or renaming a playlist).
pub fn prompt_text(
    window: &mut Window,
    cx: &mut App,
    title: &'static str,
    placeholder: &'static str,
    initial: &str,
    action: &'static str,
    on_submit: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        if !initial.is_empty() {
            state.set_value(initial.to_string(), window, cx);
            state.select_all(window, cx);
        }
        state
    });
    let on_submit = Rc::new(on_submit);
    let first_frame = Rc::new(Cell::new(true));
    window.open_dialog(cx, move |dialog, window, cx| {
        if first_frame.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let input_for_ok = input.clone();
        let submit_for_ok = on_submit.clone();
        let input_for_btn = input.clone();
        let submit_for_btn = on_submit.clone();
        dialog
            .title(title)
            .w(px(420.))
            .on_ok(move |_, window, cx| {
                let value = input_for_ok.read(cx).value().trim().to_string();
                if value.is_empty() {
                    return false;
                }
                submit_for_ok(value, window, cx);
                true
            })
            .child(
                v_flex().gap_4().child(Input::new(&input)).child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("prompt-cancel")
                                .cursor_pointer()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("prompt-ok")
                                .cursor_pointer()
                                .primary()
                                .label(action)
                                .on_click(move |_, window, cx| {
                                    let value = input_for_btn.read(cx).value().trim().to_string();
                                    if !value.is_empty() {
                                        submit_for_btn(value, window, cx);
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                ),
            )
    });
}
