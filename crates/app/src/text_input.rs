use crate::theme::Theme;
use gpui::{
    Context, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, Render,
    SharedString, Window, div, prelude::*, px,
};

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Changed(String),
    Submit(String),
    Escape,
    ArrowUp,
    ArrowDown,
}

/// Lightweight pure-GPUI text input supporting both bordered boxes and borderless ChatGPT-style pills.
pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    cursor_byte: usize,
    placeholder: SharedString,
    borderless: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            value: String::new(),
            cursor_byte: 0,
            placeholder: placeholder.into(),
            borderless: false,
        }
    }

    pub fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.value.clear();
        self.cursor_byte = 0;
        cx.emit(TextInputEvent::Changed(String::new()));
        cx.notify();
    }

    fn insert_str(&mut self, s: &str, cx: &mut Context<Self>) {
        let clean = s.replace(['\r', '\n'], " ");
        if clean.is_empty() {
            return;
        }
        self.value.insert_str(self.cursor_byte, &clean);
        self.cursor_byte += clean.len();
        cx.emit(TextInputEvent::Changed(self.value.clone()));
        cx.notify();
    }

    fn prev_char_boundary(&self, idx: usize) -> usize {
        if idx == 0 {
            return 0;
        }
        let mut i = idx - 1;
        while i > 0 && !self.value.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn next_char_boundary(&self, idx: usize) -> usize {
        if idx >= self.value.len() {
            return self.value.len();
        }
        let mut i = idx + 1;
        while i < self.value.len() && !self.value.is_char_boundary(i) {
            i += 1;
        }
        i
    }

    fn handle_mouse_down(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        self.cursor_byte = self.value.len();
        cx.stop_propagation();
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let cmd = Theme::is_cmd_modifier(&ks.modifiers);

        // Let global workspace & Pavilion Queue shortcuts bubble up
        if ks.key == "tab" {
            return;
        }
        if cmd
            && !ks.modifiers.shift
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("k")
                || ks.key.eq_ignore_ascii_case("b")
                || ks.key.eq_ignore_ascii_case("m")
                || ks.key.eq_ignore_ascii_case("o")
                || ks.key == "enter")
        {
            return;
        }
        if ks.modifiers.alt
            && !cmd
            && !ks.modifiers.shift
            && (matches!(ks.key.as_str(), "1" | "2" | "3" | "enter")
                || ks.key.eq_ignore_ascii_case("s"))
        {
            return;
        }

        if cmd {
            match ks.key.to_ascii_lowercase().as_str() {
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.insert_str(&text, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "u" => {
                    self.clear(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" => {
                    self.cursor_byte = self.value.len();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        match ks.key.as_str() {
            "enter" => {
                let text = self.value.clone();
                cx.emit(TextInputEvent::Submit(text));
                cx.stop_propagation();
            }
            "escape" => {
                cx.emit(TextInputEvent::Escape);
                cx.stop_propagation();
            }
            "up" => {
                cx.emit(TextInputEvent::ArrowUp);
                cx.stop_propagation();
            }
            "down" => {
                cx.emit(TextInputEvent::ArrowDown);
                cx.stop_propagation();
            }
            "backspace" => {
                if self.cursor_byte > 0 {
                    let prev = self.prev_char_boundary(self.cursor_byte);
                    self.value.replace_range(prev..self.cursor_byte, "");
                    self.cursor_byte = prev;
                    cx.emit(TextInputEvent::Changed(self.value.clone()));
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.cursor_byte < self.value.len() {
                    let next = self.next_char_boundary(self.cursor_byte);
                    self.value.replace_range(self.cursor_byte..next, "");
                    cx.emit(TextInputEvent::Changed(self.value.clone()));
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "left" => {
                self.cursor_byte = self.prev_char_boundary(self.cursor_byte);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                self.cursor_byte = self.next_char_boundary(self.cursor_byte);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.cursor_byte = 0;
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.cursor_byte = self.value.len();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                if !cmd
                    && !ks.modifiers.control
                    && !ks.modifiers.platform
                    && !ks.modifiers.alt
                    && let Some(kc) = &ks.key_char
                    && !kc.is_empty()
                {
                    self.insert_str(kc, cx);
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let empty = self.value.is_empty();
        let before = self.value[..self.cursor_byte].to_string();
        let after = self.value[self.cursor_byte..].to_string();

        let mut base = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(32.0))
            .text_size(px(13.5))
            .overflow_hidden()
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_key_down(cx.listener(Self::handle_key_down));

        if !self.borderless {
            base = base
                .px(px(12.0))
                .rounded(px(10.0))
                .bg(Theme::surface())
                .border_1()
                .border_color(if focused {
                    Theme::accent()
                } else {
                    Theme::border()
                });
        }

        if empty {
            if focused {
                base.child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().w(px(1.5)).h(px(15.0)).bg(Theme::accent()))
                        .child(
                            div()
                                .ml(px(2.0))
                                .text_color(Theme::dim())
                                .whitespace_nowrap()
                                .child(self.placeholder.clone()),
                        ),
                )
            } else {
                base.child(
                    div()
                        .text_color(Theme::dim())
                        .whitespace_nowrap()
                        .child(self.placeholder.clone()),
                )
            }
        } else {
            base.child(
                div()
                    .flex()
                    .items_center()
                    .text_color(Theme::text())
                    .whitespace_nowrap()
                    .child(before)
                    .when(focused, |el| {
                        el.child(div().w(px(1.5)).h(px(15.0)).bg(Theme::accent()))
                    })
                    .child(after),
            )
        }
    }
}
