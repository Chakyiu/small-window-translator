use crate::capture::Selection;
use crate::config::Config;
use crate::settings::{SettingsEvent, SettingsView};
use crate::vocab_page::{VocabEvent, VocabView};
use crate::stt;
use crate::theme;
use crate::tts;
use crate::translate::{self, TranslateResult};
use crate::ui;
use crate::vocab::{self, NewWord};
use crate::AppCommand;
use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, HighlightStyle,
    KeyBinding, KeyDownEvent, MouseButton, Pixels, ScrollHandle, SharedString, StyledText,
    Subscription, Timer, Window, actions, div, point, prelude::*, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::Duration;

actions!(popup, [Dismiss, ConfirmQuery]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some("Popup")),
        KeyBinding::new("enter", ConfirmQuery, Some("Popup")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    None,
    Source,
    Target,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpeakTarget {
    Query,
    Result(usize),
}

pub struct PopupView {
    focus: FocusHandle,
    query: String,
    source_lang: String,
    target_lang: String,
    detected: String,
    status: SharedString,
    results: Vec<TranslateResult>,
    collapsed: Vec<String>,
    query_body_scroll: ScrollHandle,
    result_body_scrolls: Vec<ScrollHandle>,
    picker: Picker,
    pinned: bool,
    editing: bool,
    permission_hint: Option<SharedString>,
    can_dismiss: bool,
    tx: Sender<AppCommand>,
    show_settings: bool,
    show_vocab: bool,
    pinned_before_overlay: bool,
    settings: Option<Entity<SettingsView>>,
    vocab: Option<Entity<VocabView>>,
    _settings_sub: Option<Subscription>,
    _vocab_sub: Option<Subscription>,
    recording: bool,
    mic: Option<stt::Session>,
    speaking: Option<SpeakTarget>,
    saved: bool,
    _activation: Option<Subscription>,
}

impl PopupView {
    pub fn new(
        cx: &mut Context<Self>,
        window: &mut Window,
        selection: Selection,
        source_lang: &str,
        target_lang: &str,
        tx: Sender<AppCommand>,
    ) -> Self {
        let query = selection.text.trim().to_string();
        let hint = if query.is_empty() {
            let status = crate::permissions::current_status();
            if !status.accessibility_ok {
                Some(SharedString::from(status.message))
            } else {
                Some(SharedString::from(
                    "No text selected. Highlight text, then press the hotkey.",
                ))
            }
        } else {
            None
        };

        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if this.can_dismiss && !this.pinned && !window.is_window_active() {
                this.can_dismiss = false;
                let tx = this.tx.clone();
                cx.defer_in(window, move |_, window, _cx| {
                    window.remove_window();
                    let _ = tx.send(AppCommand::PopupClosed);
                });
            }
        });

        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(280)).await;
            let _ = this.update(cx, |this, _cx| {
                this.can_dismiss = true;
            });
        })
        .detach();

        let detected = if query.is_empty() {
            "auto".to_string()
        } else {
            translate::detect_source(&query, "auto")
        };

        let mut popup = Self {
            focus: cx.focus_handle(),
            query,
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            detected,
            status: if selection.text.trim().is_empty() {
                "Waiting".into()
            } else {
                "Translating…".into()
            },
            results: Vec::new(),
            collapsed: Vec::new(),
            query_body_scroll: ScrollHandle::new(),
            result_body_scrolls: Vec::new(),
            picker: Picker::None,
            pinned: false,
            editing: false,
            permission_hint: hint,
            can_dismiss: false,
            tx,
            show_settings: false,
            show_vocab: false,
            pinned_before_overlay: false,
            settings: None,
            vocab: None,
            _settings_sub: None,
            _vocab_sub: None,
            recording: false,
            mic: None,
            speaking: None,
            saved: false,
            _activation: Some(activation),
        };
        popup.refresh_saved();
        popup
    }

    pub fn set_results(&mut self, results: Vec<TranslateResult>, cx: &mut Context<Self>) {
        let ok = results.iter().filter(|r| r.output.is_ok()).count();
        self.status = format!("{ok}/{} providers", results.len()).into();
        self.result_body_scrolls = (0..results.len()).map(|_| ScrollHandle::new()).collect();
        self.results = results;
        self.refresh_saved();
        cx.notify();
    }

    pub fn mark_busy(&mut self, cx: &mut Context<Self>) {
        self.status = "Translating…".into();
        self.results.clear();
        self.result_body_scrolls.clear();
        cx.notify();
    }

    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        tts::stop();
        self.speaking = None;
        if self.recording {
            self.recording = false;
            self.mic = None;
        }
        if self.show_settings {
            self.hide_settings(window, cx);
            return;
        }
        if self.show_vocab {
            self.hide_vocab(window, cx);
            return;
        }
        if self.picker != Picker::None {
            self.picker = Picker::None;
            cx.notify();
            return;
        }
        let _ = self.tx.send(AppCommand::PopupClosed);
        window.remove_window();
    }

    fn confirm(&mut self, _: &ConfirmQuery, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        self.editing = false;
        self.request_translate();
        cx.notify();
    }

    fn close_click(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, _cx: &mut Context<Self>) {
        tts::stop();
        let _ = self.tx.send(AppCommand::PopupClosed);
        window.remove_window();
    }

    fn toggle_pin(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        self.status = if self.pinned {
            "Pinned".into()
        } else {
            "Unpinned".into()
        };
        cx.notify();
    }

    fn open_settings(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.show_embedded_settings(window, cx);
    }

    fn open_words(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.show_embedded_words(window, cx);
    }

    pub fn show_embedded_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_vocab {
            self.hide_vocab(window, cx);
        }
        self.can_dismiss = false;
        self.pinned_before_overlay = self.pinned;
        self.picker = Picker::None;
        let config = Config::load();
        let tx = self.tx.clone();
        let entity = cx.new(|cx| SettingsView::embedded(cx, config, tx));
        self._settings_sub = Some(cx.subscribe_in(
            &entity,
            window,
            |this, _, _: &SettingsEvent, window, cx| {
                this.hide_settings(window, cx);
            },
        ));
        self.settings = Some(entity.clone());
        self.show_settings = true;
        window.resize(size(
            px(theme::SETTINGS_WIDTH),
            px(theme::SETTINGS_HEIGHT),
        ));
        cx.focus_view(&entity, window);
        cx.notify();
    }

    pub fn show_embedded_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_settings {
            self.hide_settings(window, cx);
        }
        self.can_dismiss = false;
        self.pinned_before_overlay = self.pinned;
        self.picker = Picker::None;
        let tx = self.tx.clone();
        let entity = cx.new(|cx| VocabView::embedded(cx, tx));
        self._vocab_sub = Some(cx.subscribe_in(
            &entity,
            window,
            |this, _, _: &VocabEvent, window, cx| {
                this.hide_vocab(window, cx);
            },
        ));
        self.vocab = Some(entity.clone());
        self.show_vocab = true;
        window.resize(size(px(theme::POPUP_WIDTH), px(theme::POPUP_HEIGHT)));
        cx.focus_view(&entity, window);
        cx.notify();
    }

    pub fn hide_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_settings {
            return;
        }
        self.show_settings = false;
        self.settings = None;
        self._settings_sub = None;
        self.finish_overlay(window, cx);
    }

    pub fn hide_vocab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_vocab {
            return;
        }
        self.show_vocab = false;
        self.vocab = None;
        self._vocab_sub = None;
        self.finish_overlay(window, cx);
    }

    fn finish_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pinned = self.pinned_before_overlay;
        self.refresh_saved();
        window.resize(size(px(theme::POPUP_WIDTH), px(theme::POPUP_HEIGHT)));
        window.focus(&self.focus);
        cx.notify();
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(280)).await;
            let _ = this.update(cx, |this, _cx| {
                this.can_dismiss = true;
            });
        })
        .detach();
    }

    fn copy_query(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.query.clone()));
            self.status = "Copied".into();
            cx.notify();
        }
    }

    fn speak_query(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (text, lang, mode) = query_speech(
            &self.query,
            &self.source_lang,
            self.display_source_code(),
        );
        self.toggle_speak(SpeakTarget::Query, &text, &lang, mode, cx);
    }

    fn speak_result(
        &mut self,
        index: usize,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(TranslateResult {
            provider,
            output: Ok(text),
        }) = self.results.get(index)
        else {
            return;
        };
        if matches!(*provider, "Youdao" | "Dictionary") {
            if let Some(word) = selected_word(&self.query).map(str::to_string) {
                let mode = if *provider == "Youdao" {
                    tts::SpeechMode::Youdao
                } else {
                    tts::SpeechMode::NaturalSystem
                };
                let lang = word_speech_lang(&word, &self.source_lang, self.display_source_code());
                self.toggle_speak(SpeakTarget::Result(index), &word, &lang, mode, cx);
                return;
            }
        }
        let (primary, _) = split_translation(text);
        let spoken = primary.to_string();
        if spoken.is_empty() {
            return;
        }
        let lang = self.target_lang.clone();
        self.toggle_speak(
            SpeakTarget::Result(index),
            &spoken,
            &lang,
            tts::SpeechMode::System,
            cx,
        );
    }

    fn toggle_speak(
        &mut self,
        target: SpeakTarget,
        text: &str,
        lang: &str,
        mode: tts::SpeechMode,
        cx: &mut Context<Self>,
    ) {
        if self.speaking == Some(target) && tts::is_speaking() {
            tts::stop();
            self.speaking = None;
            self.status = "Stopped".into();
            cx.notify();
            return;
        }
        match tts::speak_with(text, lang, mode) {
            Ok(()) => {
                self.speaking = Some(target);
                self.status = "Speaking".into();
                cx.spawn(async move |this, cx| {
                    while tts::is_speaking() {
                        Timer::after(Duration::from_millis(150)).await;
                    }
                    let _ = this.update(cx, |this, cx| {
                        if this.speaking == Some(target) {
                            this.speaking = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Err(err) => {
                self.speaking = None;
                self.status = format!("TTS: {err}").into();
            }
        }
        cx.notify();
    }

    fn clear_query(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.results.clear();
        self.reset_body_scroll();
        self.permission_hint = None;
        self.editing = true;
        self.status = "Cleared".into();
        cx.notify();
    }

    fn focus_query(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = true;
        self.picker = Picker::None;
        window.focus(&self.focus);
        cx.notify();
    }

    fn toggle_mic(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.recording {
            self.stop_and_transcribe(cx);
        } else {
            self.start_recording(cx);
        }
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        let cfg = Config::load();
        if !stt::stt_ready(&cfg.openai) {
            self.status = "Add an OpenAI API key in Settings for speech-to-text".into();
            cx.notify();
            return;
        }
        match stt::Session::start() {
            Ok(session) => {
                self.mic = Some(session);
                self.recording = true;
                self.pinned = true;
                self.can_dismiss = false;
                self.status = "Listening… click mic to stop".into();
                cx.spawn(async move |this, cx| {
                    Timer::after(Duration::from_secs(stt::MAX_SECONDS)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.recording {
                            this.stop_and_transcribe(cx);
                        }
                    });
                })
                .detach();
            }
            Err(err) => {
                self.status = format!("Mic: {err}").into();
            }
        }
        cx.notify();
    }

    fn stop_and_transcribe(&mut self, cx: &mut Context<Self>) {
        self.recording = false;
        let Some(session) = self.mic.take() else {
            cx.notify();
            return;
        };
        self.status = "Transcribing…".into();
        cx.notify();

        let wav = match session.finish() {
            Ok(bytes) => bytes,
            Err(err) => {
                self.status = format!("{err}").into();
                cx.notify();
                return;
            }
        };

        let cfg = Config::load();
        let lang = self.source_lang.clone();
        cx.spawn(async move |this, cx| {
            let text = cx
                .background_executor()
                .spawn(async move { stt::transcribe(&cfg.openai, &wav, &lang) })
                .await;
            let _ = this.update(cx, |this, cx| match text {
                Ok(spoken) => {
                    this.query = spoken;
                    this.editing = false;
                    this.status = "Transcribed".into();
                    this.request_translate();
                    cx.notify();
                }
                Err(err) => {
                    this.status = format!("STT: {err}").into();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_result(
        &mut self,
        index: usize,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(TranslateResult {
            output: Ok(text), ..
        }) = self.results.get(index)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            self.status = format!("Copied {}", self.results[index].provider).into();
            cx.notify();
        }
    }

    fn toggle_card(&mut self, provider: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.collapsed.iter().position(|p| p == provider) {
            self.collapsed.remove(i);
        } else {
            self.collapsed.push(provider.to_string());
        }
        cx.notify();
    }

    fn toggle_picker(&mut self, side: Picker, cx: &mut Context<Self>) {
        self.picker = if self.picker == side {
            Picker::None
        } else {
            side
        };
        cx.notify();
    }

    fn pick_lang(&mut self, side: Picker, code: &str, cx: &mut Context<Self>) {
        match side {
            Picker::Source => self.source_lang = code.to_string(),
            Picker::Target => self.target_lang = code.to_string(),
            Picker::None => {}
        }
        self.picker = Picker::None;
        self.request_translate();
        cx.notify();
    }

    fn swap_langs(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let src = if self.source_lang == "auto" {
            self.detected.clone()
        } else {
            self.source_lang.clone()
        };
        if src == "auto" || src.is_empty() {
            self.status = "Detect a language before swapping".into();
            cx.notify();
            return;
        }
        self.source_lang = self.target_lang.clone();
        self.target_lang = src;
        self.picker = Picker::None;
        self.request_translate();
        cx.notify();
    }

    fn request_translate(&mut self) {
        if self.query.trim().is_empty() {
            self.status = "Enter text to translate".into();
            return;
        }
        self.detected = translate::detect_source(&self.query, "auto");
        self.status = "Translating…".into();
        self.results.clear();
        self.reset_body_scroll();
        let _ = self.tx.send(AppCommand::Retranslate {
            text: self.query.clone(),
            source_lang: self.source_lang.clone(),
            target_lang: self.target_lang.clone(),
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let key = ev.keystroke.key.as_str();
        if key == "backspace" || key == "delete" {
            self.query.pop();
            cx.notify();
            return;
        }
        if let Some(ch) = ev.keystroke.key_char.as_ref() {
            if ch.chars().all(|c| !c.is_control()) {
                self.query.push_str(ch);
                cx.notify();
            }
        }
    }

    fn display_source_code(&self) -> &str {
        if self.source_lang == "auto" {
            if self.detected == "auto" {
                "auto"
            } else {
                &self.detected
            }
        } else {
            &self.source_lang
        }
    }

    fn refresh_saved(&mut self) {
        self.saved = vocab::is_saved(&self.query, self.display_source_code(), &self.target_lang);
    }

    fn reset_body_scroll(&mut self) {
        self.query_body_scroll.set_offset(point(px(0.), px(0.)));
        self.result_body_scrolls.clear();
    }

    fn save_entry(&self, translation: String, provider: &str) -> NewWord {
        NewWord {
            word: self.query.clone(),
            translation,
            source_lang: self.display_source_code().to_string(),
            target_lang: self.target_lang.clone(),
            provider: provider.to_string(),
        }
    }

    fn best_translation(&self) -> (String, &'static str) {
        for result in &self.results {
            if let Ok(text) = &result.output {
                if !text.trim().is_empty() {
                    return (text.clone(), result.provider);
                }
            }
        }
        (String::new(), "")
    }

    fn toggle_save_query(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (translation, provider) = self.best_translation();
        self.toggle_save(translation, provider, cx);
    }

    fn toggle_save_result(
        &mut self,
        index: usize,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(TranslateResult {
            provider,
            output: Ok(text),
        }) = self.results.get(index)
        else {
            return;
        };
        let provider = *provider;
        let text = text.clone();
        self.toggle_save(text, provider, cx);
    }

    fn toggle_save(&mut self, translation: String, provider: &str, cx: &mut Context<Self>) {
        match vocab::toggle(self.save_entry(translation, provider)) {
            Ok(saved) => {
                self.saved = saved;
                self.status = if saved {
                    "Saved word".into()
                } else {
                    "Removed saved word".into()
                };
            }
            Err(err) => {
                self.status = format!("Save: {err}").into();
            }
        }
        cx.notify();
    }
}

impl Focusable for PopupView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PopupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.show_vocab {
            if let Some(vocab) = self.vocab.clone() {
                return ui::page()
                    .id("popup")
                    .key_context("Popup")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::dismiss))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .child(vocab),
                    )
                    .into_any_element();
            }
        }
        if self.show_settings {
            if let Some(settings) = self.settings.clone() {
                return ui::page()
                    .id("popup")
                    .key_context("Popup")
                    .track_focus(&self.focus)
                    .on_action(cx.listener(Self::dismiss))
                    .child(self.settings_chrome(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .child(settings),
                    )
                    .into_any_element();
            }
        }

        ui::page()
            .id("popup")
            .key_context("Popup")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::confirm))
            .on_key_down(cx.listener(Self::on_key))
            .overflow_y_scroll()
            .child(self.chrome(cx))
            .child(self.query_block(window, cx))
            .child(self.lang_bar(cx))
            .children(self.picker_panel(cx))
            .children(self.permission_hint.clone().map(|hint| {
                div()
                    .px_3()
                    .pt_2()
                    .child(ui::banner(ui::BannerKind::Warn, hint.to_string()))
            }))
            .child(self.results_list(window, cx))
            .into_any_element()
    }
}

impl PopupView {
    fn settings_chrome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .justify_between()
            .items_center()
            .px_3()
            .pt_2()
            .pb_1()
            .child(ui::subtitle("Settings"))
            .child(ui::icon_btn(
                "close-embedded-settings",
                "✕",
                false,
                cx.listener(|this, _, window, cx| {
                    this.hide_settings(window, cx);
                }),
            ))
    }

    fn chrome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .justify_between()
            .items_center()
            .px_3()
            .pt_2()
            .pb_1()
            .child(ui::icon_btn(
                "pin",
                "📌",
                self.pinned,
                cx.listener(Self::toggle_pin),
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(ui::icon_btn(
                        "popup-open-words",
                        "📖",
                        false,
                        cx.listener(Self::open_words),
                    ))
                    .child(ui::icon_btn(
                        "popup-open-settings",
                        "☰",
                        false,
                        cx.listener(Self::open_settings),
                    ))
                    .child(ui::icon_btn(
                        "close",
                        "✕",
                        false,
                        cx.listener(Self::close_click),
                    )),
            )
    }

    fn query_block(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = if self.query.is_empty() {
            if self.editing {
                "│".to_string()
            } else {
                "Type or select text".to_string()
            }
        } else if self.editing {
            format!("{}│", self.query)
        } else {
            self.query.clone()
        };
        let empty = self.query.is_empty();
        let font_size = theme::QUERY_TEXT_BASE;
        let width = available_width(window, 42.);
        let line_count = if empty {
            0
        } else {
            measure_line_count(
                &self.query,
                width,
                font_size,
                gpui::FontWeight::SEMIBOLD,
                window,
            )
        };
        let scrollable = line_count > 3;
        let detected = if self.recording {
            "Listening…".to_string()
        } else if self.status.as_ref() == "Transcribing…" {
            "Transcribing…".to_string()
        } else if self.source_lang == "auto" && self.detected != "auto" {
            format!("Detected {}", translate::language_label(&self.detected))
        } else if self.status.as_ref() == "Translating…" {
            "Translating…".to_string()
        } else {
            String::new()
        };

        div()
            .px_4()
            .pt_1()
            .pb_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(
                        div()
                            .id("query")
                            .flex_1()
                            .min_w(px(0.))
                            .cursor_text()
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::focus_query))
                            .text_size(px(font_size))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if empty { theme::muted() } else { theme::text() })
                            .max_h(px(three_line_height(font_size)))
                            .overflow_y_scroll()
                            .track_scroll(&self.query_body_scroll)
                            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                            .child(query),
                    )
                    .when(scrollable, |el| {
                        el.child(body_scrollbar(
                            "query-scrollbar",
                            self.query_body_scroll.clone(),
                            font_size,
                            line_count,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(ui::icon_btn(
                                "speak-query",
                                if self.speaking == Some(SpeakTarget::Query) {
                                    "⏹"
                                } else {
                                    "🔊"
                                },
                                self.speaking == Some(SpeakTarget::Query),
                                cx.listener(Self::speak_query),
                            ))
                            .child(ui::icon_btn(
                                "mic",
                                if self.recording { "●" } else { "🎤" },
                                self.recording,
                                cx.listener(Self::toggle_mic),
                            ))
                            .child(ui::icon_btn(
                                "copy-query",
                                "⧉",
                                false,
                                cx.listener(Self::copy_query),
                            ))
                            .child(ui::icon_btn(
                                "save-query",
                                if self.saved { "★" } else { "☆" },
                                self.saved,
                                cx.listener(Self::toggle_save_query),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::link())
                                    .child(detected),
                            ),
                    )
                    .child(ui::icon_btn(
                        "clear",
                        "✕",
                        false,
                        cx.listener(Self::clear_query),
                    )),
            )
    }

    fn lang_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let src_code = self.display_source_code().to_string();
        let src_auto = self.source_lang == "auto";
        let tgt = self.target_lang.clone();

        div()
            .mx_3()
            .mt_1()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::bar())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(ui::lang_pill(
                "src-lang",
                self.picker == Picker::Source,
                cx.listener(|this, _, _, cx| this.toggle_picker(Picker::Source, cx)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(if src_auto { "▾ Auto" } else { "▾" }),
            )
            .child(
                div()
                    .text_sm()
                    .child(format!(
                        "{} {}",
                        translate::language_short(&src_code),
                        translate::language_flag(&src_code)
                    )),
            ))
            .child(ui::icon_btn(
                "swap",
                "⇌",
                false,
                cx.listener(Self::swap_langs),
            ))
            .child(ui::lang_pill(
                "tgt-lang",
                self.picker == Picker::Target,
                cx.listener(|this, _, _, cx| this.toggle_picker(Picker::Target, cx)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child("▾"),
            )
            .child(
                div().text_sm().child(format!(
                    "{} {}",
                    translate::language_short(&tgt),
                    translate::language_flag(&tgt)
                )),
            ))
    }

    fn picker_panel(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let side = self.picker;
        if side == Picker::None {
            return None;
        }
        let current = match side {
            Picker::Source => self.source_lang.as_str(),
            Picker::Target => self.target_lang.as_str(),
            Picker::None => "",
        };
        let langs: &[&str] = match side {
            Picker::Source => translate::source_language_cycle(),
            _ => translate::language_cycle(),
        };
        let mut chips = Vec::new();
        for (i, code) in langs.iter().enumerate() {
            let selected = current == *code;
            let code_owned = (*code).to_string();
            chips.push(
                ui::chip(
                    ("pick", i),
                    format!(
                        "{}  {}",
                        translate::language_flag(code),
                        translate::language_short(code)
                    ),
                    selected,
                    cx.listener(move |this, _, _, cx| {
                        this.pick_lang(side, &code_owned, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        Some(
            div()
                .mx_3()
                .mt_2()
                .p_2()
                .rounded_lg()
                .bg(theme::card())
                .border_1()
                .border_color(theme::border())
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .children(chips),
        )
    }

    fn results_list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut cards = Vec::new();
        if self.results.is_empty() && self.status.as_ref() == "Translating…" {
            cards.push(
                div()
                    .mx_3()
                    .mt_2()
                    .child(ui::banner(ui::BannerKind::Info, "Translating…"))
                    .into_any_element(),
            );
        }
        for (index, result) in self.results.iter().enumerate() {
            let open = !self.collapsed.iter().any(|p| p == result.provider);
            let (body, ok) = match &result.output {
                Ok(text) => (text.clone(), true),
                Err(err) => (err.clone(), false),
            };
            let provider = result.provider;
            let copy = cx.listener(move |this, ev, window, cx| {
                this.copy_result(index, ev, window, cx);
            });
            let speak = cx.listener(move |this, ev, window, cx| {
                this.speak_result(index, ev, window, cx);
            });
            let speaking_this = self.speaking == Some(SpeakTarget::Result(index));
            let toggle = cx.listener(move |this, _, _, cx| {
                this.toggle_card(provider, cx);
            });
            let body_text = body.trim().to_string();
            let font_size = theme::RESULT_TEXT_BASE;
            let width = available_width(window, 58.);
            let line_count = if !body_text.is_empty() {
                measure_line_count(
                    &body_text,
                    width,
                    font_size,
                    gpui::FontWeight::NORMAL,
                    window,
                )
            } else {
                0
            };
            let scrollable = line_count > 3;
            let body_scroll = self
                .result_body_scrolls
                .get(index)
                .cloned()
                .unwrap_or_default();
            let wordlike = self.query.chars().count() <= 32 && !self.query.contains('\n');

            cards.push(
                div()
                    .mx_3()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .bg(theme::card())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .id(("hdr", index))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .cursor_pointer()
                            .on_mouse_up(MouseButton::Left, toggle)
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(ui::provider_mark(provider))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(provider.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::muted())
                                    .child(if open { "▾" } else { "▸" }),
                            ),
                    )
                    .when(open, |el| {
                        el.child(
                            div()
                                .px_3()
                                .pb_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .when(wordlike && ok, |el| {
                                    el.child(
                                        div()
                                            .text_lg()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(self.query.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(("result-body", index))
                                                .flex_1()
                                                .min_w(px(0.))
                                                .min_h(px(0.))
                                                .text_size(px(font_size))
                                                .text_color(if ok { theme::text() } else { theme::danger() })
                                                .max_h(px(three_line_height(font_size)))
                                                .overflow_y_scroll()
                                                .track_scroll(&body_scroll)
                                                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                                .child(continuous_text(&body_text, ok)),
                                        )
                                        .when(scrollable, |el| {
                                            el.child(body_scrollbar(
                                                ("result-scrollbar", index),
                                                body_scroll.clone(),
                                                font_size,
                                                line_count,
                                            ))
                                        }),
                                ),
                        )
                        .when(ok, |el| {
                            el.child(
                                div()
                                    .px_3()
                                    .pb_2()
                                    .flex()
                                    .flex_row()
                                    .gap_2()
                                    .child(ui::icon_btn(
                                        ("speak", index),
                                        if speaking_this { "⏹" } else { "🔊" },
                                        speaking_this,
                                        speak,
                                    ))
                                    .child(ui::icon_btn(
                                        ("copy", index),
                                        "⧉",
                                        false,
                                        copy,
                                    ))
                                    .child(ui::icon_btn(
                                        ("save", index),
                                        if self.saved { "★" } else { "☆" },
                                        self.saved,
                                        cx.listener(move |this, ev, window, cx| {
                                            this.toggle_save_result(index, ev, window, cx);
                                        }),
                                    )),
                            )
                        })
                    })
                    .into_any_element(),
            );
        }
        div().flex().flex_col().pb_3().children(cards)
    }
}

fn available_width(window: &Window, inset: f32) -> Pixels {
    let width = window.viewport_size().width - px(inset);
    if width < px(1.) { px(1.) } else { width }
}

fn measure_line_count(
    text: &str,
    width: Pixels,
    font_size: f32,
    weight: gpui::FontWeight,
    window: &Window,
) -> usize {
    let mut style = window.text_style();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    let Ok(lines) = window.text_system().shape_text(
        SharedString::from(text.to_string()),
        px(font_size),
        &[run],
        Some(width),
        None,
    ) else {
        return usize::MAX;
    };
    lines.iter().map(|line| line.wrap_boundaries.len() + 1).sum()
}

const TEXT_LINE_HEIGHT_RATIO: f32 = 1.618034;
const BODY_SCROLLBAR_WIDTH: f32 = 6.;

fn three_line_height(font_size: f32) -> f32 {
    font_size * TEXT_LINE_HEIGHT_RATIO * 3.
}

fn scrollbar_thumb(viewport_height: f32, content_height: f32, scroll_top: f32) -> (f32, f32) {
    let thumb_height =
        (viewport_height * viewport_height / content_height).clamp(18., viewport_height);
    let thumb_travel = (viewport_height - thumb_height).max(0.);
    let max_offset = (content_height - viewport_height).max(1.);
    let thumb_top = (scroll_top / max_offset * thumb_travel).clamp(0., thumb_travel);
    (thumb_height, thumb_top)
}

fn scroll_max_offset(scroll: &ScrollHandle, measured: f32) -> f32 {
    let actual = f32::from(scroll.max_offset().height);
    if actual > 0. { actual } else { measured }
}

struct ScrollbarDragState {
    scroll: ScrollHandle,
    grab_offset: Rc<RefCell<Option<f32>>>,
    thumb_travel: f32,
    measured_max_offset: f32,
}

struct ScrollbarDragView;

impl Render for ScrollbarDragView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(1.)).h(px(1.))
    }
}

fn body_scrollbar(
    id: impl Into<gpui::ElementId>,
    scroll: ScrollHandle,
    font_size: f32,
    line_count: usize,
) -> impl IntoElement {
    let viewport_height = three_line_height(font_size);
    let content_height = line_count as f32 * font_size * TEXT_LINE_HEIGHT_RATIO;
    let measured_max_offset = (content_height - viewport_height).max(0.);
    let max_offset = scroll_max_offset(&scroll, measured_max_offset);
    let scroll_top = (-f32::from(scroll.offset().y)).max(0.);
    let (thumb_height, thumb_top) =
        scrollbar_thumb(viewport_height, viewport_height + max_offset, scroll_top);
    let thumb_travel = (viewport_height - thumb_height).max(0.);
    let drag_state = ScrollbarDragState {
        scroll: scroll.clone(),
        grab_offset: Rc::new(RefCell::new(None)),
        thumb_travel,
        measured_max_offset,
    };
    let press_scroll = scroll.clone();
    let press_grab_offset = drag_state.grab_offset.clone();

    div()
        .id(id)
        .w(px(BODY_SCROLLBAR_WIDTH))
        .h(px(viewport_height))
        .flex_none()
        .rounded_xs()
        .bg(theme::bar())
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |event, _, _| {
            let track_top = f32::from(press_scroll.bounds().top());
            let mouse_y = f32::from(event.position.y);
            *press_grab_offset.borrow_mut() =
                Some((mouse_y - track_top - thumb_top).clamp(0., thumb_height));
        })
        .on_drag(drag_state, |_, _, _, cx| cx.new(|_| ScrollbarDragView))
        .on_drag_move(|event, window, cx| {
            let (scroll, grab_offset, thumb_travel, measured_max_offset) = {
                let drag: &ScrollbarDragState = event.drag(cx);
                (
                    drag.scroll.clone(),
                    *drag.grab_offset.borrow(),
                    drag.thumb_travel,
                    drag.measured_max_offset,
                )
            };
            let Some(grab_offset) = grab_offset else {
                return;
            };
            if thumb_travel <= 0. {
                return;
            }
            let track_top = f32::from(event.bounds.top());
            let mouse_y = f32::from(event.event.position.y);
            let thumb_top = (mouse_y - track_top - grab_offset).clamp(0., thumb_travel);
            let max_offset = scroll_max_offset(&scroll, measured_max_offset);
            scroll.set_offset(point(px(0.), px(-(thumb_top / thumb_travel) * max_offset)));
            window.refresh();
            cx.stop_propagation();
        })
        .child(
            div()
                .absolute()
                .top(px(thumb_top))
                .left(px(0.))
                .w_full()
                .h(px(thumb_height))
                .rounded_xs()
                .bg(theme::muted()),
        )
}

fn continuous_text(text: &str, mute_extra: bool) -> StyledText {
    let styled = StyledText::new(text.to_string());
    if !mute_extra {
        return styled;
    }
    if let Some(newline) = text.find('\n') {
        let start = newline + 1;
        if start < text.len() {
            return styled.with_highlights([(
                start..text.len(),
                HighlightStyle {
                    color: Some(theme::muted().into()),
                    ..Default::default()
                },
            )]);
        }
    }
    styled
}

fn split_translation(text: &str) -> (&str, &str) {
    match text.find('\n') {
        Some(i) => (text[..i].trim(), text[i + 1..].trim()),
        None => (text.trim(), ""),
    }
}

fn query_speech(
    text: &str,
    configured: &str,
    detected: &str,
) -> (String, String, tts::SpeechMode) {
    if let Some(word) = selected_word(text) {
        let lang = word_speech_lang(word, configured, detected);
        return (word.to_string(), lang, tts::SpeechMode::Youdao);
    }
    (text.to_string(), detected.to_string(), tts::SpeechMode::System)
}

fn word_speech_lang(word: &str, configured: &str, detected: &str) -> String {
    if configured != "auto" && !configured.is_empty() {
        return configured.to_string();
    }
    let ascii_letters = word.chars().any(|c| c.is_ascii_alphabetic())
        && word
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'');
    if ascii_letters {
        "en".to_string()
    } else {
        detected.to_string()
    }
}

fn selected_word(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.chars().any(char::is_whitespace) {
        return None;
    }
    let word = text.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'');
    if word.is_empty() {
        None
    } else {
        Some(word)
    }
}

#[cfg(test)]
mod tests {
    use super::{query_speech, scrollbar_thumb, selected_word, word_speech_lang};
    use crate::tts::SpeechMode;

    #[test]
    fn scrollbar_thumb_reaches_bottom_at_end() {
        let (thumb_height, initial_top) = scrollbar_thumb(90., 180., 0.);
        let (_, end_top) = scrollbar_thumb(90., 180., 90.);

        assert_eq!(thumb_height, 45.);
        assert_eq!(initial_top, 0.);
        assert_eq!(end_top, 45.);
        assert_eq!(end_top + thumb_height, 90.);
    }

    #[test]
    fn scrollbar_thumb_has_minimum_draggable_size() {
        let (thumb_height, _) = scrollbar_thumb(90., 1800., 0.);
        assert_eq!(thumb_height, 18.);
    }

    #[test]
    fn selected_word_accepts_one_word_and_trims_punctuation() {
        assert_eq!(selected_word(" hello "), Some("hello"));
        assert_eq!(selected_word("“hello”"), Some("hello"));
        assert_eq!(selected_word("don't"), Some("don't"));
        assert_eq!(selected_word("你好"), Some("你好"));
    }

    #[test]
    fn selected_word_rejects_phrases() {
        assert_eq!(selected_word("two words"), None);
        assert_eq!(selected_word("hello\nworld"), None);
        assert_eq!(selected_word(""), None);
    }

    #[test]
    fn word_speech_lang_uses_english_for_ascii_words_on_auto() {
        assert_eq!(word_speech_lang("apple", "auto", "fr"), "en");
        assert_eq!(word_speech_lang("don't", "auto", "auto"), "en");
        assert_eq!(word_speech_lang("bonjour", "fr", "fr"), "fr");
        assert_eq!(word_speech_lang("你好", "auto", "zh"), "zh");
    }

    #[test]
    fn query_speech_uses_youdao_for_single_words() {
        assert_eq!(
            query_speech("Reuse", "auto", "en"),
            ("Reuse".to_string(), "en".to_string(), SpeechMode::Youdao)
        );
        assert_eq!(
            query_speech("bonjour", "fr", "fr"),
            ("bonjour".to_string(), "fr".to_string(), SpeechMode::Youdao)
        );
    }

    #[test]
    fn query_speech_keeps_system_voice_for_phrases() {
        assert_eq!(
            query_speech("two words", "auto", "en"),
            (
                "two words".to_string(),
                "en".to_string(),
                SpeechMode::System
            )
        );
    }
}
