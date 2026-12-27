use crate::AppCommand;
use crate::autostart;
use crate::config::{AiProvider, Config, DEFAULT_AI_PROMPT, DEFAULT_HOTKEY};
use crate::permissions;
use crate::theme;
use crate::translate;
use crate::ui;
use crate::update;
use crate::vocab;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, KeyDownEvent, SharedString,
    Window, actions, div, prelude::*, px,
};
use std::sync::mpsc::Sender;

actions!(settings, [CloseSettings, SaveSettings]);

pub enum SettingsEvent {
    Dismiss,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseSettings, Some("Settings")),
        KeyBinding::new("cmd-s", SaveSettings, Some("Settings")),
        KeyBinding::new("ctrl-s", SaveSettings, Some("Settings")),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    General,
    Providers,
    Ai,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Hotkey,
    DeeplKey,
    OpenAiKey,
    OpenAiBase,
    OpenAiModel,
    WhisperModel,
    LibreEndpoint,
    LibreKey,
    IpcPort,
    AiEnable,
    AiChipOpenAi,
    AiChipGemini,
    AiChipAnthropic,
    AiChipCompat,
    AiKey,
    AiBase,
    AiModel,
    AiThinking,
    AiPrompt,
    AiReset,
    AiClose,
    AiSave,
}

pub struct SettingsView {
    focus: FocusHandle,
    field_focus: FocusHandle,
    page: Page,
    active: Field,
    recording: bool,
    dirty: bool,
    config: Config,
    status: SharedString,
    permission: SharedString,
    permission_ok: bool,
    tx: Sender<AppCommand>,
    embedded: bool,
    update_checking: bool,
    update_installing: bool,
    update_message: SharedString,
    update_url: Option<String>,
    update_open_label: Option<&'static str>,
    update_installable: Option<update::InstallableUpdate>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    pub fn new(cx: &mut Context<Self>, config: Config, tx: Sender<AppCommand>) -> Self {
        Self::create(cx, config, tx, false)
    }

    pub fn embedded(cx: &mut Context<Self>, config: Config, tx: Sender<AppCommand>) -> Self {
        Self::create(cx, config, tx, true)
    }

    fn create(
        cx: &mut Context<Self>,
        config: Config,
        tx: Sender<AppCommand>,
        embedded: bool,
    ) -> Self {
        let perm = permissions::current_status();
        let mut config = config;
        config.start_at_login = autostart::is_enabled();
        Self {
            focus: cx.focus_handle(),
            field_focus: cx.focus_handle(),
            page: Page::General,
            active: Field::Hotkey,
            recording: false,
            dirty: false,
            permission: SharedString::from(perm.message),
            permission_ok: perm.accessibility_ok,
            config,
            status: SharedString::from("Ready"),
            tx,
            embedded,
            update_checking: false,
            update_installing: false,
            update_message: SharedString::from(format!(
                "Installed version {}",
                update::current_version()
            )),
            update_url: None,
            update_open_label: None,
            update_installable: None,
        }
    }

    fn close(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.embedded {
            let _ = self.tx.send(AppCommand::CloseEmbeddedSettings);
            cx.emit(SettingsEvent::Dismiss);
            return;
        }
        window.remove_window();
    }

    fn close_click(&mut self, _: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.close(&CloseSettings, window, cx);
    }

    fn save_action(&mut self, _: &SaveSettings, _window: &mut Window, cx: &mut Context<Self>) {
        self.persist(cx);
    }

    fn save(&mut self, _: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.persist(cx);
    }

    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.config.ipc_port == 0 {
            self.status = "IPC port must be between 1 and 65535".into();
            cx.notify();
            return;
        }
        match self.config.save() {
            Ok(path) => {
                self.dirty = false;
                match autostart::set_enabled(self.config.start_at_login) {
                    Ok(()) => {
                        self.status = format!("Saved {}", path.display()).into();
                    }
                    Err(err) => {
                        self.status = format!("Saved, but start at login failed: {err}").into();
                    }
                }
                let _ = self.tx.send(AppCommand::ReloadConfig);
            }
            Err(err) => {
                self.status = format!("Save failed: {err}").into();
            }
        }
        cx.notify();
    }

    fn open_config(
        &mut self,
        _: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(path) = Config::config_path() {
            let _ = self.config.save();
            self.dirty = false;
            cx.open_with_system(&path);
            self.status = format!("Opened {}", path.display()).into();
        }
        cx.notify();
    }

    fn open_accessibility(
        &mut self,
        _: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(url) = permissions::accessibility_settings_url() {
            cx.open_url(url);
        }
        let perm = permissions::current_status();
        self.permission = SharedString::from(perm.message);
        self.permission_ok = perm.accessibility_ok;
        cx.notify();
    }

    fn check_update(
        &mut self,
        _: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_checking || self.update_installing {
            return;
        }
        self.update_checking = true;
        self.update_message = "Checking for updates…".into();
        self.update_url = None;
        self.update_open_label = None;
        self.update_installable = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update_checking = false;
                match result {
                    Ok(outcome) => {
                        this.update_url = outcome.open_url().map(str::to_string);
                        this.update_open_label = outcome.open_label();
                        this.update_installable = outcome.installable().cloned();
                        this.update_message = outcome.message().into();
                    }
                    Err(err) => {
                        this.update_url = None;
                        this.update_open_label = None;
                        this.update_installable = None;
                        this.update_message = format!("Update check failed: {err}").into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_update(
        &mut self,
        _: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plan) = self.update_installable.clone() else {
            return;
        };
        if self.update_checking || self.update_installing {
            return;
        }
        self.update_installing = true;
        self.update_message = "Downloading update…".into();
        cx.notify();
        let tx = self.tx.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::download_and_apply(&plan) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update_installing = false;
                match result {
                    Ok(()) => {
                        this.update_message = "Update will finish after the app closes…".into();
                        let _ = tx.send(AppCommand::Quit);
                    }
                    Err(err) => {
                        this.update_message = format!("Update failed: {err}").into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_update_page(
        &mut self,
        _: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(url) = &self.update_url {
            cx.open_url(url);
        }
    }

    fn go_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.recording = false;
        self.active = match page {
            Page::General => Field::Hotkey,
            Page::Providers => Field::DeeplKey,
            Page::Ai => Field::AiEnable,
            Page::Advanced => Field::IpcPort,
        };
        cx.notify();
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.status = "Unsaved changes".into();
    }

    fn toggle_deepl(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.deepl.enabled = !self.config.deepl.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_deepl_pro(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.deepl.use_pro = !self.config.deepl.use_pro;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_openai(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.openai.enabled = !self.config.openai.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_libre(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.libre.enabled = !self.config.libre.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_google(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.google.enabled = !self.config.google.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_youdao(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.youdao.enabled = !self.config.youdao.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_apple(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.apple.enabled = !self.config.apple.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_ai(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.ai.enabled = !self.config.ai.enabled;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_ai_thinking(
        &mut self,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.ai.allow_thinking = !self.config.ai.allow_thinking;
        self.mark_dirty();
        cx.notify();
    }

    fn set_ai_provider(&mut self, provider: AiProvider, cx: &mut Context<Self>) {
        self.config.ai.provider = provider;
        self.mark_dirty();
        cx.notify();
    }

    fn reset_ai_prompt(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.config.ai.prompt = DEFAULT_AI_PROMPT.to_string();
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_start_at_login(
        &mut self,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.start_at_login = !self.config.start_at_login;
        self.mark_dirty();
        cx.notify();
    }

    fn toggle_show_in_menu_bar(
        &mut self,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.show_in_menu_bar = !self.config.show_in_menu_bar;
        self.mark_dirty();
        cx.notify();
    }

    fn start_record(
        &mut self,
        _: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording = true;
        self.status = "Recording hotkey — press the shortcut".into();
        window.focus(&self.focus);
        cx.notify();
    }

    fn set_language(&mut self, code: &str, cx: &mut Context<Self>) {
        self.config.target_lang = code.to_string();
        self.mark_dirty();
        cx.notify();
    }

    fn focus_field(
        &mut self,
        field: Field,
        _event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active = field;
        self.recording = false;
        window.focus(&self.field_focus);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if key == "escape" {
            if self.recording {
                self.recording = false;
                self.status = "Cancelled".into();
                cx.notify();
                return;
            }
            self.close(&CloseSettings, window, cx);
            return;
        }
        if self.recording {
            if let Some(spec) = keystroke_to_hotkey(&ev.keystroke) {
                self.config.hotkey = spec;
                self.recording = false;
                self.mark_dirty();
                self.status = format!("Hotkey set to {}", self.config.hotkey).into();
                cx.notify();
            }
            return;
        }

        if key == "tab" {
            self.active = next_field(self.active, self.page);
            cx.notify();
            return;
        }
        if self.page == Page::Ai
            && (key == "enter" || key == "space")
            && self.activate_ai_control(window, cx)
        {
            return;
        }
        if key == "enter" && self.active == Field::AiPrompt {
            self.config.ai.prompt.push('\n');
            self.mark_dirty();
            cx.notify();
            return;
        }
        if key == "backspace" || key == "delete" {
            if self.active == Field::IpcPort {
                let mut s = self.config.ipc_port.to_string();
                s.pop();
                self.config.ipc_port = s.parse().unwrap_or(0);
                self.mark_dirty();
            } else if self.active_string_opt().is_some() {
                self.active_string().pop();
                self.mark_dirty();
            }
            cx.notify();
            return;
        }
        if let Some(ch) = ev.keystroke.key_char.as_ref() {
            if ch.chars().all(|c| !c.is_control()) {
                if self.active == Field::IpcPort {
                    if ch.chars().all(|c| c.is_ascii_digit()) {
                        let mut s = if self.config.ipc_port == 0 {
                            String::new()
                        } else {
                            self.config.ipc_port.to_string()
                        };
                        s.push_str(ch);
                        if let Ok(port) = s.parse::<u16>() {
                            self.config.ipc_port = port;
                            self.mark_dirty();
                        }
                    }
                } else if self.active_string_opt().is_some() {
                    self.active_string().push_str(ch);
                    self.mark_dirty();
                }
                cx.notify();
            }
        }
    }

    fn activate_ai_control(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.active {
            Field::AiEnable => {
                self.config.ai.enabled = !self.config.ai.enabled;
                self.mark_dirty();
                cx.notify();
                true
            }
            Field::AiChipOpenAi => {
                self.set_ai_provider(AiProvider::Openai, cx);
                true
            }
            Field::AiChipGemini => {
                self.set_ai_provider(AiProvider::Gemini, cx);
                true
            }
            Field::AiChipAnthropic => {
                self.set_ai_provider(AiProvider::Anthropic, cx);
                true
            }
            Field::AiChipCompat => {
                self.set_ai_provider(AiProvider::OpenaiCompatible, cx);
                true
            }
            Field::AiThinking => {
                self.config.ai.allow_thinking = !self.config.ai.allow_thinking;
                self.mark_dirty();
                cx.notify();
                true
            }
            Field::AiReset => {
                self.config.ai.prompt = DEFAULT_AI_PROMPT.to_string();
                self.mark_dirty();
                cx.notify();
                true
            }
            Field::AiClose => {
                self.close(&CloseSettings, window, cx);
                true
            }
            Field::AiSave => {
                self.persist(cx);
                true
            }
            _ => false,
        }
    }

    fn active_string_opt(&mut self) -> Option<&mut String> {
        match self.active {
            Field::Hotkey
            | Field::DeeplKey
            | Field::OpenAiKey
            | Field::OpenAiBase
            | Field::OpenAiModel
            | Field::WhisperModel
            | Field::LibreEndpoint
            | Field::LibreKey
            | Field::AiKey
            | Field::AiBase
            | Field::AiModel
            | Field::AiPrompt => Some(self.active_string()),
            _ => None,
        }
    }

    fn active_string(&mut self) -> &mut String {
        match self.active {
            Field::Hotkey => &mut self.config.hotkey,
            Field::DeeplKey => &mut self.config.deepl.api_key,
            Field::OpenAiKey => &mut self.config.openai.api_key,
            Field::OpenAiBase => &mut self.config.openai.base_url,
            Field::OpenAiModel => &mut self.config.openai.model,
            Field::WhisperModel => &mut self.config.openai.whisper_model,
            Field::LibreEndpoint => &mut self.config.libre.endpoint,
            Field::LibreKey => &mut self.config.libre.api_key,
            Field::IpcPort => unreachable!("port uses numeric editor"),
            Field::AiKey => &mut self.config.ai.selected_mut().api_key,
            Field::AiBase => &mut self.config.ai.selected_mut().base_url,
            Field::AiModel => &mut self.config.ai.selected_mut().model,
            Field::AiPrompt => &mut self.config.ai.prompt,
            _ => unreachable!("non-text field"),
        }
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = f64::from(window.viewport_size().width) < 640.0;
        ui::page()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::save_action))
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .when(narrow, |el| el.child(self.tab_strip(cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.))
                    .when(!narrow, |el| el.child(self.sidebar(cx)))
                    .child(self.body(cx)),
            )
            .child(self.footer(cx))
    }
}

impl SettingsView {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(theme::SETTINGS_SIDEBAR))
            .h_full()
            .px_3()
            .py_4()
            .gap_1()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .child(
                div()
                    .px_3()
                    .pb_3()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_start()
                    .child(
                        div()
                            .child(ui::heading("swtrans"))
                            .child(ui::subtitle("Settings"))
                            .child(ui::subtitle(format!("v{}", update::current_version()))),
                    )
                    .child(ui::icon_btn(
                        "settings-close",
                        "✕",
                        false,
                        cx.listener(Self::close_click),
                    )),
            )
            .when(self.embedded, |el| {
                el.child(ui::ghost_button(
                    "back-query",
                    "← Query",
                    cx.listener(|this, _, window, cx| {
                        this.close(&CloseSettings, window, cx);
                    }),
                ))
            })
            .child(ui::nav_item(
                "nav-general",
                "General",
                self.page == Page::General,
                cx.listener(|this, _, _, cx| this.go_page(Page::General, cx)),
            ))
            .child(ui::nav_item(
                "nav-providers",
                "Providers",
                self.page == Page::Providers,
                cx.listener(|this, _, _, cx| this.go_page(Page::Providers, cx)),
            ))
            .child(ui::nav_item(
                "nav-ai",
                "AI",
                self.page == Page::Ai,
                cx.listener(|this, _, _, cx| this.go_page(Page::Ai, cx)),
            ))
            .child(ui::nav_item(
                "nav-advanced",
                "Advanced",
                self.page == Page::Advanced,
                cx.listener(|this, _, _, cx| this.go_page(Page::Advanced, cx)),
            ))
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .gap_1()
            .px_2()
            .py_2()
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .child(ui::nav_item(
                "tab-general",
                "General",
                self.page == Page::General,
                cx.listener(|this, _, _, cx| this.go_page(Page::General, cx)),
            ))
            .child(ui::nav_item(
                "tab-providers",
                "Providers",
                self.page == Page::Providers,
                cx.listener(|this, _, _, cx| this.go_page(Page::Providers, cx)),
            ))
            .child(ui::nav_item(
                "tab-ai",
                "AI",
                self.page == Page::Ai,
                cx.listener(|this, _, _, cx| this.go_page(Page::Ai, cx)),
            ))
            .child(ui::nav_item(
                "tab-advanced",
                "Advanced",
                self.page == Page::Advanced,
                cx.listener(|this, _, _, cx| this.go_page(Page::Advanced, cx)),
            ))
    }

    fn body(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.page {
            Page::General => self.general_page(cx),
            Page::Providers => self.providers_page(cx),
            Page::Ai => self.ai_page(cx),
            Page::Advanced => self.advanced_page(cx),
        };
        div()
            .id("settings-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p_5()
            .gap_4()
            .overflow_y_scroll()
            .child(content)
    }

    fn general_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(ui::heading("General"))
            .child(ui::subtitle(
                "Select text in any app, then press the hotkey.",
            ))
            .child(
                ui::card()
                    .child(ui::label("STARTUP"))
                    .child(ui::toggle(
                        "start-at-login",
                        "Start at login",
                        self.config.start_at_login,
                        cx.listener(Self::toggle_start_at_login),
                    ))
                    .child(ui::subtitle(
                        "Launch swtrans in the tray when you log in.",
                    )),
            )
            .when(cfg!(target_os = "macos"), |el| {
                el.child(
                    ui::card()
                        .child(ui::label("MENU BAR"))
                        .child(ui::toggle(
                            "show-in-menu-bar",
                            "Show in menu bar",
                            self.config.show_in_menu_bar,
                            cx.listener(Self::toggle_show_in_menu_bar),
                        ))
                        .child(ui::subtitle(
                            "Save to apply. While hidden, open Settings with the hotkey or swtrans settings.",
                        )),
                )
            })
            .child(ui::banner(
                if self.permission_ok {
                    ui::BannerKind::Ok
                } else {
                    ui::BannerKind::Warn
                },
                self.permission.clone().to_string(),
            ))
            .when(permissions::accessibility_settings_url().is_some(), |el| {
                el.child(ui::ghost_button(
                    "ax",
                    "Open Accessibility settings",
                    cx.listener(Self::open_accessibility),
                ))
            })
            .child(
                ui::card()
                    .child(ui::label("HOTKEY"))
                    .child(ui::field(
                        "hotkey-field",
                        "Select-translate",
                        self.config.hotkey.clone(),
                        DEFAULT_HOTKEY,
                        self.active == Field::Hotkey,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::Hotkey, ev, window, cx)
                        }),
                    ))
                    .child(ui::ghost_button(
                        "record",
                        if self.recording {
                            "Recording — press keys"
                        } else {
                            "Record hotkey"
                        },
                        cx.listener(Self::start_record),
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("TARGET LANGUAGE"))
                    .child(ui::subtitle(translate::language_label(
                        &self.config.target_lang,
                    )))
                    .child(language_chips(&self.config.target_lang, cx)),
            )
            .child(
                ui::card()
                    .child(ui::label("UPDATES"))
                    .child(ui::subtitle(self.update_message.clone().to_string()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .child(ui::ghost_button(
                                "check-update",
                                if self.update_checking {
                                    "Checking…"
                                } else if self.update_installing {
                                    "Installing…"
                                } else {
                                    "Check for update"
                                },
                                cx.listener(Self::check_update),
                            ))
                            .when(self.update_installable.is_some(), |el| {
                                el.child(ui::primary_button(
                                    "install-update",
                                    if self.update_installing {
                                        "Installing…"
                                    } else {
                                        "Install and restart"
                                    },
                                    cx.listener(Self::install_update),
                                ))
                            })
                            .when(self.update_url.is_some(), |el| {
                                el.child(ui::ghost_button(
                                    "open-update",
                                    self.update_open_label.unwrap_or("Open download page"),
                                    cx.listener(Self::open_update_page),
                                ))
                            }),
                    ),
            )
    }

    fn providers_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(ui::heading("Providers"))
            .child(ui::subtitle(
                "Enable one or more services. Queries run in parallel.",
            ))
            .child(
                ui::card()
                    .child(ui::label("DEEPL"))
                    .child(ui::toggle(
                        "deepl-on",
                        "Enabled",
                        self.config.deepl.enabled,
                        cx.listener(Self::toggle_deepl),
                    ))
                    .child(ui::toggle(
                        "deepl-pro",
                        "Use DeepL Pro endpoint",
                        self.config.deepl.use_pro,
                        cx.listener(Self::toggle_deepl_pro),
                    ))
                    .child(ui::field(
                        "deepl-key",
                        "API key",
                        mask_if_long(&self.config.deepl.api_key, self.active == Field::DeeplKey),
                        "DeepL-Auth-Key",
                        self.active == Field::DeeplKey,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::DeeplKey, ev, window, cx)
                        }),
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("OPENAI-COMPATIBLE"))
                    .child(ui::subtitle(
                        "Chat translations plus speech-to-text via /v1/audio/transcriptions (Whisper).",
                    ))
                    .child(ui::toggle(
                        "openai-on",
                        "Enabled",
                        self.config.openai.enabled,
                        cx.listener(Self::toggle_openai),
                    ))
                    .child(ui::field(
                        "openai-key",
                        "API key",
                        mask_if_long(&self.config.openai.api_key, self.active == Field::OpenAiKey),
                        "sk-…",
                        self.active == Field::OpenAiKey,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::OpenAiKey, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "openai-base",
                        "Base URL",
                        self.config.openai.base_url.clone(),
                        "https://api.openai.com/v1",
                        self.active == Field::OpenAiBase,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::OpenAiBase, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "openai-model",
                        "Chat model",
                        self.config.openai.model.clone(),
                        "gpt-4o-mini",
                        self.active == Field::OpenAiModel,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::OpenAiModel, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "whisper-model",
                        "Speech-to-text model",
                        self.config.openai.whisper_model.clone(),
                        "whisper-1",
                        self.active == Field::WhisperModel,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::WhisperModel, ev, window, cx)
                        }),
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("LIBRETRANSLATE"))
                    .child(ui::toggle(
                        "libre-on",
                        "Enabled",
                        self.config.libre.enabled,
                        cx.listener(Self::toggle_libre),
                    ))
                    .child(ui::field(
                        "libre-url",
                        "Endpoint",
                        self.config.libre.endpoint.clone(),
                        "http://localhost:5000",
                        self.active == Field::LibreEndpoint,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::LibreEndpoint, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "libre-key",
                        "API key (optional)",
                        self.config.libre.api_key.clone(),
                        "optional",
                        self.active == Field::LibreKey,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::LibreKey, ev, window, cx)
                        }),
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("YOUDAO DICTIONARY"))
                    .child(ui::subtitle(
                        "Unofficial dict.youdao.com lookup. No API key. Word entries and sentence translation.",
                    ))
                    .child(ui::toggle(
                        "youdao-on",
                        "Enabled",
                        self.config.youdao.enabled,
                        cx.listener(Self::toggle_youdao),
                    )),
            )
            .when(cfg!(target_os = "macos"), |el| {
                el.child(
                    ui::card()
                        .child(ui::label("APPLE DICTIONARY"))
                        .child(ui::subtitle(
                            "macOS Dictionary.app data. No API key. Best for single words.",
                        ))
                        .child(ui::toggle(
                            "apple-on",
                            "Enabled",
                            self.config.apple.enabled,
                            cx.listener(Self::toggle_apple),
                        )),
                )
            })
            .child(
                ui::card()
                    .child(ui::label("GOOGLE (UNOFFICIAL)"))
                    .child(ui::banner(
                        ui::BannerKind::Warn,
                        "No API key. Can break and may violate Google ToS. Off by default.",
                    ))
                    .child(ui::toggle(
                        "google-on",
                        "Enabled",
                        self.config.google.enabled,
                        cx.listener(Self::toggle_google),
                    )),
            )
    }

    fn ai_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let provider = self.config.ai.provider;
        let creds = self.config.ai.selected().clone();
        let warning = self.config.ai.missing_setup_warning();
        let prompt_shown = if self.config.ai.prompt.is_empty() {
            DEFAULT_AI_PROMPT.to_string()
        } else {
            self.config.ai.prompt.clone()
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(ui::heading("AI translation"))
            .child(ui::subtitle(
                "Optional. Off by default. Youdao, DeepL, and the other translators stay as they are.",
            ))
            .when_some(warning, |el, text| {
                el.child(ui::banner(ui::BannerKind::Warn, text))
            })
            .child(
                ui::card()
                    .child(ui::label("ENABLE"))
                    .child(ai_toggle(
                        "ai-on",
                        "Use AI translation",
                        self.config.ai.enabled,
                        self.active == Field::AiEnable,
                        cx.listener(Self::toggle_ai),
                    ))
                    .child(ui::subtitle(
                        "Adds one extra result card. Existing translators keep running.",
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("PROVIDER"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .child(ai_chip(
                                "ai-openai",
                                "OpenAI",
                                provider == AiProvider::Openai,
                                self.active == Field::AiChipOpenAi,
                                cx.listener(|this, _, _, cx| {
                                    this.set_ai_provider(AiProvider::Openai, cx)
                                }),
                            ))
                            .child(ai_chip(
                                "ai-gemini",
                                "Gemini",
                                provider == AiProvider::Gemini,
                                self.active == Field::AiChipGemini,
                                cx.listener(|this, _, _, cx| {
                                    this.set_ai_provider(AiProvider::Gemini, cx)
                                }),
                            ))
                            .child(ai_chip(
                                "ai-anthropic",
                                "Anthropic",
                                provider == AiProvider::Anthropic,
                                self.active == Field::AiChipAnthropic,
                                cx.listener(|this, _, _, cx| {
                                    this.set_ai_provider(AiProvider::Anthropic, cx)
                                }),
                            ))
                            .child(ai_chip(
                                "ai-compat",
                                "OpenAI-compatible",
                                provider == AiProvider::OpenaiCompatible,
                                self.active == Field::AiChipCompat,
                                cx.listener(|this, _, _, cx| {
                                    this.set_ai_provider(AiProvider::OpenaiCompatible, cx)
                                }),
                            )),
                    )
                    .child(ui::subtitle(
                        "Each provider keeps its own key, base URL, and model when you switch.",
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label(provider.settings_label().to_ascii_uppercase()))
                    .child(ui::field(
                        "ai-key",
                        "API key",
                        mask_if_long(&creds.api_key, self.active == Field::AiKey),
                        provider.key_placeholder(),
                        self.active == Field::AiKey,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::AiKey, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "ai-base",
                        "Base URL",
                        creds.base_url.clone(),
                        match provider {
                            AiProvider::OpenaiCompatible => "http://localhost:11434/v1",
                            AiProvider::Gemini => {
                                "https://generativelanguage.googleapis.com/v1beta"
                            }
                            AiProvider::Anthropic => "https://api.anthropic.com",
                            AiProvider::Openai => "https://api.openai.com/v1",
                        },
                        self.active == Field::AiBase,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::AiBase, ev, window, cx)
                        }),
                    ))
                    .child(ui::field(
                        "ai-model",
                        "Model",
                        creds.model.clone(),
                        match provider {
                            AiProvider::OpenaiCompatible => "llama3.2",
                            AiProvider::Gemini => "gemini-3.5-flash-lite",
                            AiProvider::Anthropic => "claude-haiku-5-5",
                            AiProvider::Openai => "gpt-6-luna",
                        },
                        self.active == Field::AiModel,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::AiModel, ev, window, cx)
                        }),
                    ))
                    .child(ui::subtitle(
                        "Keys stay in the local config file. They are masked here, never logged, and never committed.",
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("THINKING"))
                    .child(ai_toggle(
                        "ai-think",
                        "Allow thinking",
                        self.config.ai.allow_thinking,
                        self.active == Field::AiThinking,
                        cx.listener(Self::toggle_ai_thinking),
                    ))
                    .child(ui::subtitle(
                        "Translation does not need reasoning. Leave this off unless a model requires it. Off maps to the lowest thinking setting each provider allows.",
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("PROMPT"))
                    .child(prompt_field(
                        prompt_shown,
                        self.active == Field::AiPrompt,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::AiPrompt, ev, window, cx)
                        }),
                    ))
                    .child(ui::subtitle(
                        "Placeholders: {text} {source_lang} {target_lang} {source_label} {target_label}",
                    ))
                    .child(ai_ghost(
                        "reset-prompt",
                        "Reset prompt",
                        self.active == Field::AiReset,
                        cx.listener(Self::reset_ai_prompt),
                    )),
            )
    }

    fn advanced_page(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let path = Config::config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "(unknown)".into());
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(ui::heading("Advanced"))
            .child(
                ui::card()
                    .child(ui::label("LOCAL TRIGGER"))
                    .child(ui::subtitle(
                        "Wayland and scripts can call the running app over localhost.",
                    ))
                    .child(ui::field(
                        "ipc-port",
                        "IPC port",
                        self.config.ipc_port.to_string(),
                        "18765",
                        self.active == Field::IpcPort,
                        cx.listener(|this, ev, window, cx| {
                            this.focus_field(Field::IpcPort, ev, window, cx)
                        }),
                    ))
                    .child(ui::subtitle(format!(
                        "swtrans translate-selection   or   curl 127.0.0.1:{}/selection_translate",
                        self.config.ipc_port
                    ))),
            )
            .child(
                ui::card()
                    .child(ui::label("CONFIG FILE"))
                    .child(ui::subtitle(path))
                    .child(ui::ghost_button(
                        "open-cfg",
                        "Open config file",
                        cx.listener(Self::open_config),
                    )),
            )
            .child(
                ui::card()
                    .child(ui::label("SAVED WORDS"))
                    .child(ui::subtitle(
                        vocab::db_path()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| "(unknown)".into()),
                    )),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .justify_between()
            .items_center()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::card())
            .child(ui::subtitle(self.status.clone().to_string()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(ui::subtitle(if self.dirty { "Unsaved" } else { "" }))
                    .child(ai_ghost(
                        "settings-footer-close",
                        if self.embedded { "Back" } else { "Close" },
                        self.page == Page::Ai && self.active == Field::AiClose,
                        cx.listener(Self::close_click),
                    ))
                    .child({
                        let save = ui::primary_button("save", "Save", cx.listener(Self::save));
                        div()
                            .rounded_md()
                            .border_2()
                            .border_color(
                                if self.page == Page::Ai && self.active == Field::AiSave {
                                    theme::accent()
                                } else {
                                    theme::card()
                                },
                            )
                            .child(save)
                    }),
            )
    }
}

fn next_field(current: Field, page: Page) -> Field {
    match page {
        Page::General => Field::Hotkey,
        Page::Advanced => Field::IpcPort,
        Page::Providers => match current {
            Field::DeeplKey => Field::OpenAiKey,
            Field::OpenAiKey => Field::OpenAiBase,
            Field::OpenAiBase => Field::OpenAiModel,
            Field::OpenAiModel => Field::WhisperModel,
            Field::WhisperModel => Field::LibreEndpoint,
            Field::LibreEndpoint => Field::LibreKey,
            Field::LibreKey => Field::DeeplKey,
            _ => Field::DeeplKey,
        },
        Page::Ai => match current {
            Field::AiEnable => Field::AiChipOpenAi,
            Field::AiChipOpenAi => Field::AiChipGemini,
            Field::AiChipGemini => Field::AiChipAnthropic,
            Field::AiChipAnthropic => Field::AiChipCompat,
            Field::AiChipCompat => Field::AiKey,
            Field::AiKey => Field::AiBase,
            Field::AiBase => Field::AiModel,
            Field::AiModel => Field::AiThinking,
            Field::AiThinking => Field::AiPrompt,
            Field::AiPrompt => Field::AiReset,
            Field::AiReset => Field::AiClose,
            Field::AiClose => Field::AiSave,
            Field::AiSave => Field::AiEnable,
            _ => Field::AiEnable,
        },
    }
}

fn ai_toggle(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    on: bool,
    focused: bool,
    handler: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .min_h(px(44.))
        .flex()
        .items_center()
        .rounded_md()
        .border_2()
        .border_color(if focused {
            theme::accent()
        } else {
            theme::card()
        })
        .child(ui::toggle(id, label, on, handler))
}

fn ai_chip(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    selected: bool,
    focused: bool,
    handler: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .rounded_md()
        .border_2()
        .border_color(if focused {
            theme::accent()
        } else {
            theme::card()
        })
        .child(ui::chip(id, label, selected, handler))
}

fn ai_ghost(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    focused: bool,
    handler: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .rounded_md()
        .border_2()
        .border_color(if focused {
            theme::accent()
        } else {
            theme::card()
        })
        .child(ui::ghost_button(id, label, handler))
}

fn prompt_field(
    value: String,
    active: bool,
    handler: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let shown = if active { format!("{value}│") } else { value };
    div()
        .id("ai-prompt")
        .min_h(px(132.))
        .max_h(px(220.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(if active { theme::field() } else { theme::bg() })
        .border_1()
        .border_color(if active {
            theme::accent()
        } else {
            theme::border()
        })
        .cursor_pointer()
        .on_mouse_up(gpui::MouseButton::Left, handler)
        .children(shown.split('\n').map(|line| {
            div()
                .text_sm()
                .text_color(theme::text())
                .child(if line.is_empty() {
                    " ".to_string()
                } else {
                    line.to_string()
                })
        }))
}

fn language_chips(current: &str, cx: &mut Context<SettingsView>) -> impl IntoElement {
    div().flex().flex_row().flex_wrap().gap_2().children(
        translate::language_cycle()
            .iter()
            .enumerate()
            .map(|(i, code)| {
                let selected = current == *code;
                let code_owned = (*code).to_string();
                ui::chip(
                    ("lang", i),
                    format!(
                        "{}  {}",
                        translate::language_flag(code),
                        translate::language_short(code)
                    ),
                    selected,
                    cx.listener(move |this, _, _, cx| {
                        this.set_language(&code_owned, cx);
                    }),
                )
            }),
    )
}

fn mask_if_long(value: &str, editing: bool) -> String {
    if editing || value.len() <= 4 {
        value.to_string()
    } else {
        format!("••••{}", &value[value.len().saturating_sub(4)..])
    }
}

fn keystroke_to_hotkey(ks: &gpui::Keystroke) -> Option<String> {
    let key = ks.key.as_str();
    if matches!(
        key,
        "control" | "alt" | "shift" | "cmd" | "meta" | "super" | "fn"
    ) {
        return None;
    }
    let mut parts = Vec::new();
    if ks.modifiers.control {
        parts.push("Ctrl");
    }
    if ks.modifiers.alt {
        parts.push("Alt");
    }
    if ks.modifiers.shift {
        parts.push("Shift");
    }
    if ks.modifiers.platform {
        parts.push("Cmd");
    }
    if parts.is_empty() {
        return None;
    }
    let name = if key.len() == 1 {
        key.to_ascii_uppercase()
    } else {
        let mut c = key.chars();
        match c.next() {
            Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
            None => key.to_string(),
        }
    };
    parts.push(name.as_str());
    Some(parts.join("+"))
}
