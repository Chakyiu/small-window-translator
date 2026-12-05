use crate::AppCommand;
use crate::theme;
use crate::translate;
use crate::ui;
use crate::vocab::{self, Word};
use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, KeyDownEvent,
    KeyUpEvent, SharedString, Window, actions, div, prelude::*, px,
};
use std::sync::mpsc::Sender;

actions!(vocab_page, [CloseVocab]);

pub enum VocabEvent {
    Dismiss,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseVocab, Some("Vocab"))]);
}

pub struct VocabView {
    focus: FocusHandle,
    field_focus: FocusHandle,
    review_focus: FocusHandle,
    review_primary_focus: FocusHandle,
    editing: bool,
    words: Vec<Word>,
    load_error: Option<String>,
    filter: String,
    review_i: Option<usize>,
    review_revealed: bool,
    swallow_review_keyup: bool,
    status: SharedString,
    tx: Sender<AppCommand>,
    embedded: bool,
}

impl EventEmitter<VocabEvent> for VocabView {}

impl VocabView {
    pub fn new(cx: &mut Context<Self>, tx: Sender<AppCommand>) -> Self {
        Self::create(cx, tx, false)
    }

    pub fn embedded(cx: &mut Context<Self>, tx: Sender<AppCommand>) -> Self {
        Self::create(cx, tx, true)
    }

    fn create(cx: &mut Context<Self>, tx: Sender<AppCommand>, embedded: bool) -> Self {
        let (words, load_error, status) = match vocab::list() {
            Ok(words) => (words, None, None),
            Err(err) => (
                Vec::new(),
                Some(err.to_string()),
                Some(format!("Words: {err}")),
            ),
        };
        let status = status
            .unwrap_or_else(|| format!("{} saved", words.len()))
            .into();
        Self {
            focus: cx.focus_handle(),
            field_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            review_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            review_primary_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            editing: true,
            words,
            load_error,
            filter: String::new(),
            review_i: None,
            review_revealed: false,
            swallow_review_keyup: false,
            status,
            tx,
            embedded,
        }
    }

    fn close(&mut self, _: &CloseVocab, window: &mut Window, cx: &mut Context<Self>) {
        if self.review_i.is_some() {
            self.review_i = None;
            self.review_revealed = false;
            self.editing = true;
            window.focus(&self.field_focus);
            cx.notify();
            return;
        }
        if self.embedded {
            let _ = self.tx.send(AppCommand::CloseEmbeddedVocab);
            cx.emit(VocabEvent::Dismiss);
            return;
        }
        window.remove_window();
    }

    fn close_click(&mut self, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.review_i = None;
        self.review_revealed = false;
        self.close(&CloseVocab, window, cx);
        let _ = ev;
    }

    fn back_to_query(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.review_i = None;
        self.review_revealed = false;
        self.close(&CloseVocab, window, cx);
    }

    fn reload(&mut self) {
        match vocab::list() {
            Ok(words) => {
                self.words = words;
                self.load_error = None;
                self.status = format!("{} saved", self.words.len()).into();
            }
            Err(err) => {
                self.load_error = Some(err.to_string());
                self.status = format!("Words: {err}").into();
            }
        }
    }

    fn filtered(&self) -> Vec<&Word> {
        let q = self.filter.trim().to_lowercase();
        self.words
            .iter()
            .filter(|w| {
                q.is_empty()
                    || w.word.to_lowercase().contains(&q)
                    || w.translation.to_lowercase().contains(&q)
            })
            .collect()
    }

    fn focus_search(
        &mut self,
        _: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing = true;
        window.focus(&self.field_focus);
        cx.notify();
    }

    fn begin_review(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.filtered().is_empty() {
            self.status = "No words to review".into();
            cx.notify();
            return false;
        }
        self.review_i = Some(0);
        self.review_revealed = false;
        self.editing = false;
        self.status = "Review".into();
        window.focus(&self.review_primary_focus);
        cx.notify();
        true
    }

    fn start_review(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_review(window, cx);
    }

    fn exit_review(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.review_i = None;
        self.review_revealed = false;
        self.editing = true;
        window.focus(&self.field_focus);
        cx.notify();
    }

    fn reveal_review(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.review_revealed = true;
        cx.notify();
    }

    fn next_review(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let filtered: Vec<i64> = self.filtered().into_iter().map(|w| w.id).collect();
        let Some(i) = self.review_i else {
            return;
        };
        let mut review_error = false;
        if let Some(id) = filtered.get(i) {
            if let Err(err) = vocab::mark_reviewed(*id) {
                self.status = format!("Review: {err}").into();
                review_error = true;
            }
        }
        let next = i + 1;
        if next >= filtered.len() {
            self.review_i = None;
            self.review_revealed = false;
            self.editing = true;
            self.reload();
            self.status = "Review finished".into();
            window.focus(&self.field_focus);
        } else {
            self.review_i = Some(next);
            self.review_revealed = false;
            if !review_error {
                self.status = format!("Review {}/{}", next + 1, filtered.len()).into();
            }
        }
        cx.notify();
    }

    fn delete_word(&mut self, id: i64, _cx: &mut Context<Self>) -> bool {
        match vocab::delete(id) {
            Ok(()) => {
                if let Some(i) = self.review_i {
                    let n = self.filtered().len().saturating_sub(1);
                    if n == 0 {
                        self.review_i = None;
                        self.review_revealed = false;
                        self.editing = true;
                    } else if i >= n {
                        self.review_i = Some(n - 1);
                        self.review_revealed = false;
                    }
                }
                self.reload();
                true
            }
            Err(err) => {
                self.status = format!("Delete failed: {err}").into();
                false
            }
        }
    }

    fn delete_list_word(
        &mut self,
        id: i64,
        position: usize,
        shown_before: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.delete_word(id, cx) {
            if position + 1 < shown_before {
                window.focus_next();
            } else {
                window.focus(&self.review_focus);
            }
        }
        cx.notify();
    }

    fn typing_focused(&self, window: &Window, cx: &App) -> bool {
        match window.focused(cx) {
            None => true,
            Some(handle) => handle == self.focus || handle == self.field_focus,
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            self.close(&CloseVocab, window, cx);
            return;
        }
        if key == "tab" {
            if ev.keystroke.modifiers.shift {
                window.focus_prev();
            } else {
                window.focus_next();
            }
            return;
        }
        if self.review_i.is_some() {
            return;
        }
        if !self.editing || !self.typing_focused(window, cx) {
            return;
        }
        if key == "enter" {
            if self.begin_review(window, cx) {
                self.swallow_review_keyup = true;
            }
            return;
        }
        if key == "backspace" || key == "delete" {
            self.filter.pop();
            cx.notify();
            return;
        }
        if let Some(ch) = ev.keystroke.key_char.as_ref() {
            if ch.chars().all(|c| !c.is_control()) {
                self.filter.push_str(ch);
                cx.notify();
            }
        }
    }

    fn capture_key_up(&mut self, ev: &KeyUpEvent, window: &mut Window, _: &mut Context<Self>) {
        if self.swallow_review_keyup
            && (ev.keystroke.key == "enter" || ev.keystroke.key == "space")
        {
            self.swallow_review_keyup = false;
            window.prevent_default();
        }
    }
}

impl Focusable for VocabView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.field_focus.clone()
    }
}

impl Render for VocabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = f64::from(window.viewport_size().width) < 360.0;
        let search_focused =
            self.editing && self.review_i.is_none() && self.typing_focused(window, cx);
        let review_i = self.review_i;
        ui::page()
            .id("vocab")
            .key_context("Vocab")
            .tab_group()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .capture_key_up(cx.listener(Self::capture_key_up))
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .child(self.header(cx))
            .when(review_i.is_none(), |el| {
                el.child(self.command_area(cx, narrow, search_focused))
            })
            .when_some(review_i, |el, i| el.child(self.review_progress(i)))
            .child(self.scroll_area(cx))
            .when_some(review_i, |el, i| el.child(self.review_actions(i, cx)))
            .child(self.footer())
    }
}

impl VocabView {
    fn centered_column() -> gpui::Div {
        div().w_full().max_w(px(640.)).mx_auto().flex().flex_col()
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .px_4()
            .pt_3()
            .pb_2()
            .border_b_1()
            .border_color(theme::border())
            .child(
                Self::centered_column()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.))
                            .child(ui::heading("Saved words"))
                            .child(ui::subtitle("Local vocabulary")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .when(self.embedded, |el| {
                                el.child(vocab_ghost_button(
                                    "vocab-back",
                                    "← Query",
                                    10000,
                                    cx.listener(Self::back_to_query),
                                ))
                            })
                            .child(vocab_ghost_button(
                                "vocab-close",
                                "✕",
                                10001,
                                cx.listener(Self::close_click),
                            )),
                    ),
            )
    }

    fn command_area(
        &mut self,
        cx: &mut Context<Self>,
        narrow: bool,
        search_focused: bool,
    ) -> impl IntoElement {
        let filtered_count = self.filtered().len();
        let total = self.words.len();
        let count = if self.filter.trim().is_empty() {
            format!("{} saved", total)
        } else {
            format!("{} shown · {} saved", filtered_count, total)
        };
        let search = self.search_field(cx, search_focused);
        let review = vocab_tracked_primary_button(
            "start-review",
            "Review",
            1,
            self.review_focus.clone(),
            cx.listener(Self::start_review),
        );
        let controls = if narrow {
            div().flex().flex_col().gap_2().child(search).child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(review)
                    .child(caption(count.clone())),
            )
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(0.)).child(search))
                .child(review)
        };
        div()
            .w_full()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(theme::border())
            .child(
                Self::centered_column()
                    .gap_2()
                    .child(controls)
                    .when(!narrow, |el| el.child(caption(count))),
            )
    }

    fn search_field(&self, cx: &mut Context<Self>, focused: bool) -> gpui::Stateful<gpui::Div> {
        let empty = self.filter.is_empty();
        let (shown, muted) = if empty && focused {
            ("│".to_string(), false)
        } else if empty {
            ("Filter saved words".to_string(), true)
        } else if focused {
            (format!("{}│", self.filter), false)
        } else {
            (self.filter.clone(), false)
        };
        div()
            .id("vocab-search")
            .track_focus(&self.field_focus)
            .flex()
            .flex_col()
            .gap_1()
            .min_h(px(44.))
            .px_3()
            .py_2()
            .rounded_md()
            .bg(if focused { theme::field() } else { theme::bg() })
            .border_1()
            .border_color(if focused {
                theme::accent()
            } else {
                theme::border()
            })
            .cursor_pointer()
            .focus(|s| s.border_2().border_color(theme::accent()))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(Self::focus_search))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(vocab_muted_strong())
                    .child("Search"),
            )
            .child(
                div()
                    .text_sm()
                    .truncate()
                    .text_color(if muted {
                        vocab_muted_strong()
                    } else {
                        theme::text()
                    })
                    .child(shown),
            )
    }

    fn scroll_area(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if let Some(i) = self.review_i {
            self.review_content(i)
        } else {
            self.list_content(cx)
        };
        div()
            .id("vocab-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .px_4()
            .py_3()
            .overflow_y_scroll()
            .child(Self::centered_column().gap_3().child(content))
    }

    fn list_content(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        if let Some(err) = self.load_error.clone() {
            return state_panel(
                "Couldn't load saved words",
                format!("The local vocabulary database could not be opened. Details: {err}"),
                true,
            );
        }
        let filtered: Vec<Word> = self.filtered().into_iter().cloned().collect();
        let total = self.words.len();
        if filtered.is_empty() {
            if total == 0 {
                return state_panel(
                    "No saved words yet",
                    "Translate something, then press ★.".to_string(),
                    false,
                );
            }
            return state_panel(
                "No matches",
                "No saved words match the current filter.".to_string(),
                false,
            );
        }

        div()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(theme::card())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .children(filtered.into_iter().enumerate().map(|(row_index, word)| {
                let id = word.id;
                let langs = format!(
                    "{} → {}",
                    translate::language_short(&word.source_lang),
                    translate::language_short(&word.target_lang)
                );
                let metadata = if word.provider.is_empty() {
                    langs
                } else {
                    format!("{} · {}", word.provider, langs)
                };
                let preview = first_line(&word.translation);
                let shown_before = self.filtered().len();
                let row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .truncate()
                                    .child(word.word.clone()),
                            )
                            .when(!preview.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_sm()
                                        .text_color(theme::text())
                                        .truncate()
                                        .child(preview),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(vocab_muted_strong())
                                    .truncate()
                                    .child(metadata),
                            ),
                    )
                    .child(vocab_ghost_button(
                        ("del-word", id as usize),
                        "Delete",
                        10 + row_index as isize,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.delete_list_word(id, row_index, shown_before, window, cx)
                        }),
                    ));
                if row_index == 0 {
                    row
                } else {
                    row.border_t_1().border_color(theme::border())
                }
            }))
    }

    fn review_progress(&self, index: usize) -> impl IntoElement {
        let total = self.filtered().len();
        div()
            .w_full()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(theme::border())
            .child(
                Self::centered_column()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Review"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(vocab_muted_strong())
                            .child(format!("{}/{}", index + 1, total)),
                    ),
            )
    }

    fn review_content(&mut self, index: usize) -> gpui::Div {
        let filtered: Vec<Word> = self.filtered().into_iter().cloned().collect();
        let Some(word) = filtered.get(index).cloned() else {
            return state_panel("Nothing to review", "Back to list".to_string(), false);
        };
        ui::card()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(word.word.clone()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(vocab_muted_strong())
                    .child(format!(
                        "{} → {}",
                        translate::language_label(&word.source_lang),
                        translate::language_label(&word.target_lang)
                    )),
            )
            .when(self.review_revealed, |el| {
                el.child(
                    div()
                        .text_base()
                        .text_color(theme::text())
                        .whitespace_normal()
                        .child(if word.translation.is_empty() {
                            "(no translation saved)".to_string()
                        } else {
                            word.translation.clone()
                        }),
                )
            })
            .when(!self.review_revealed, |el| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(vocab_muted_strong())
                        .child("Tap Show to reveal the translation."),
                )
            })
    }

    fn review_actions(&mut self, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered: Vec<Word> = self.filtered().into_iter().cloned().collect();
        let total = filtered.len();
        let id = filtered.get(index).map(|word| word.id).unwrap_or_default();
        let next_label = if index + 1 >= total { "Done" } else { "Next" };
        let next_button = if self.review_revealed {
            vocab_tracked_primary_button(
                "next-review",
                next_label,
                0,
                self.review_primary_focus.clone(),
                cx.listener(Self::next_review),
            )
        } else {
            vocab_ghost_button("next-review", next_label, 1, cx.listener(Self::next_review))
        };
        div()
            .w_full()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme::border())
            .child(
                Self::centered_column()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .when(!self.review_revealed, |el| {
                        el.child(vocab_tracked_primary_button(
                            "reveal-review",
                            "Show",
                            0,
                            self.review_primary_focus.clone(),
                            cx.listener(Self::reveal_review),
                        ))
                    })
                    .child(next_button)
                    .child(vocab_ghost_button(
                        "delete-review",
                        "Delete",
                        2,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if this.delete_word(id, cx) && this.review_i.is_none() {
                                window.focus(&this.field_focus);
                            }
                            cx.notify();
                        }),
                    ))
                    .child(vocab_ghost_button(
                        "exit-review",
                        "Back to list",
                        3,
                        cx.listener(Self::exit_review),
                    )),
            )
    }

    fn footer(&self) -> impl IntoElement {
        div()
            .w_full()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::card())
            .child(
                Self::centered_column().child(
                    div()
                        .text_xs()
                        .text_color(vocab_muted_strong())
                        .truncate()
                        .child(self.status.clone().to_string()),
                ),
            )
    }
}

fn caption(text: String) -> gpui::Div {
    div().text_xs().text_color(vocab_muted_strong()).child(text)
}

fn state_panel(title: &str, body: String, error: bool) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .p_4()
        .rounded_lg()
        .bg(theme::card())
        .border_1()
        .border_color(if error {
            theme::danger()
        } else {
            theme::border()
        })
        .text_center()
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title.to_string()),
        )
        .child(div().text_sm().text_color(vocab_muted_strong()).child(body))
}

fn vocab_tracked_primary_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    tab_index: isize,
    focus_handle: FocusHandle,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    vocab_button(id, label, tab_index, true, Some(focus_handle), handler)
}

fn vocab_ghost_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    tab_index: isize,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    vocab_button(id, label, tab_index, false, None, handler)
}

fn vocab_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    tab_index: isize,
    primary: bool,
    focus_handle: Option<FocusHandle>,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let fill = if primary {
        vocab_accent_fill()
    } else {
        theme::card()
    };
    let hover = if primary {
        vocab_accent_hover()
    } else {
        theme::field()
    };
    let button = div()
        .id(id.into())
        .min_w(px(44.))
        .min_h(px(44.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .border_2()
        .border_color(gpui::transparent_black())
        .cursor_pointer();
    let button = if let Some(focus_handle) = focus_handle {
        button.track_focus(&focus_handle)
    } else {
        button.focusable().tab_index(tab_index)
    };
    button
        .focus(|s| s.border_color(theme::accent()))
        .on_click(handler)
        .child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(fill)
                .border_1()
                .border_color(if primary { fill } else { theme::border() })
                .text_sm()
                .text_color(theme::text())
                .hover(|s| s.bg(hover))
                .child(label.into()),
        )
}

fn vocab_accent_fill() -> gpui::Rgba {
    gpui::rgb(0x0068d1)
}

fn vocab_accent_hover() -> gpui::Rgba {
    gpui::rgb(0x0070c9)
}

fn vocab_muted_strong() -> gpui::Rgba {
    gpui::rgb(0x9a9aa0)
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}
