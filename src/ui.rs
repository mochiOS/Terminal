//! Native terminal workspace chrome. PTYs, VT parsing and preferences live outside this module.
use crate::{
    settings::{self, Profile, Settings},
    workspace::Workspace,
};
use appcore::localization::Language;
use appcore::prelude::*;
use viewkit::theme::component_metrics::editor as ui_size;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};
use viewkit::platform::PointerButton;
use viewkit::{
    event::{ContextMenuItem, ContextMenuRequest, EventContext, EventResult, ViewEvent},
    view::{Constraints, MeasureContext, PaintContext},
};
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Action {
    New(usize),
    Close,
    Split(bool),
    NextPane,
    Find,
    Search(bool),
    Copy,
    Paste,
    SelectAll,
    Clear,
    Zoom(i8),
    Commands,
    Settings,
    SaveSettings,
    Cancel,
    Confirm,
    EditProfile(usize),
    AddProfile,
    RemoveProfile,
    DefaultProfile,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Commands,
    Settings,
    ClosePane,
    CloseWindow,
    Paste,
}
#[derive(Clone)]
struct Field {
    state: TextFieldInteractionState,
    view: Rc<TextField>,
}
impl Field {
    fn new(placeholder: &str) -> Self {
        let state = TextFieldInteractionState::new();
        Self {
            view: Rc::new(TextField::with_interaction(state.clone()).placeholder(placeholder)),
            state,
        }
    }
}
struct Choice {
    value: State<String>,
    options: &'static [(&'static str, &'static str)],
    language: Language,
    cached: RefCell<Option<(String, Rc<Picker>)>>,
}
impl Choice {
    fn new(
        value: &str,
        options: &'static [(&'static str, &'static str)],
        language: Language,
    ) -> Rc<Self> {
        Rc::new(Self {
            value: State::new(value.into()),
            options,
            language,
            cached: RefCell::new(None),
        })
    }
    fn display_value<'a>(&self, value: &'a str) -> &'a str {
        self.options
            .iter()
            .find(|(key, _)| *key == value)
            .map_or(value, |(key, japanese)| self.language.text(key, japanese))
    }

    fn picker(&self) -> Rc<Picker> {
        let value = self.value.get();
        if let Some((old, picker)) = self.cached.borrow().as_ref() {
            if *old == value {
                return picker.clone();
            }
        }
        let mut picker = Picker::new(self.display_value(&value));
        for &(key, japanese) in self.options {
            let state = self.value.clone();
            picker = picker.option(self.language.text(key, japanese), move || {
                state.set(key.to_owned())
            });
        }
        let picker = Rc::new(picker);
        self.cached.replace(Some((value, picker.clone())));
        picker
    }
}
struct ChoiceView(Rc<Choice>);
impl View for ChoiceView {
    fn measure(&self, c: Constraints, m: &mut MeasureContext<'_>) -> Size {
        self.0.picker().measure(c, m)
    }
    fn paint(&self, b: Rect, c: &mut PaintContext<'_>) {
        self.0.picker().paint(b, c)
    }
    fn handle_event(&self, b: Rect, e: &ViewEvent, c: &mut EventContext<'_>) -> EventResult {
        self.0.picker().handle_event(b, e, c)
    }
}
struct Editor {
    language: Language,
    draft: RefCell<Settings>,
    selected: Cell<usize>,
    name: Field,
    program: Field,
    args: Field,
    directory: Field,
    font: State<f32>,
    font_interaction: SliderInteractionState,
    history: Field,
    palette: Rc<Choice>,
    cursor: Rc<Choice>,
    copy: State<bool>,
    confirm: State<bool>,
    copy_interaction: SwitchInteractionState,
    confirm_interaction: SwitchInteractionState,
    scroll: ScrollState,
    profile_picker: RefCell<Option<(Vec<String>, usize, Rc<Picker>)>>,
}
impl Editor {
    fn new(settings: Settings, language: Language) -> Self {
        let editor = Self {
            language,
            font: State::new(settings.font_size),
            history: Field::new(language.text("Lines", "行数")),
            palette: Choice::new(
                &settings.palette,
                &[
                    ("System", "システム設定"),
                    ("Light", "ライト"),
                    ("Dark", "ダーク"),
                ],
                language,
            ),
            cursor: Choice::new(
                &settings.cursor,
                &[
                    ("Bar", "縦線"),
                    ("Block", "ブロック"),
                    ("Underline", "下線"),
                ],
                language,
            ),
            copy: State::new(settings.copy_on_select),
            confirm: State::new(settings.confirm_close),
            draft: RefCell::new(settings),
            selected: Cell::new(0),
            name: Field::new(language.text("Profile name", "プロファイル名")),
            program: Field::new(
                language.text("Absolute executable path", "実行ファイルの絶対パス"),
            ),
            args: Field::new(language.text(
                "Arguments (quotes supported)",
                "引数（引用符を使用できます）",
            )),
            directory: Field::new(
                language.text("Inherit current directory", "現在のディレクトリを引き継ぐ"),
            ),
            font_interaction: SliderInteractionState::new(),
            copy_interaction: SwitchInteractionState::new(),
            confirm_interaction: SwitchInteractionState::new(),
            scroll: ScrollState::new(),
            profile_picker: RefCell::new(None),
        };
        editor
            .history
            .state
            .set_value(editor.draft.borrow().scrollback.to_string());
        editor.load_profile(0);
        editor
    }
    fn load_profile(&self, index: usize) {
        let draft = self.draft.borrow();
        let p = &draft.profiles[index];
        self.selected.set(index);
        self.name.state.set_value(&p.name);
        self.program.state.set_value(&p.program);
        self.args
            .state
            .set_value(settings::format_arguments(&p.arguments));
        self.directory.state.set_value(&p.directory);
    }
    fn flush(&self) -> Result<(), String> {
        let p = Profile {
            name: self.name.state.value(),
            program: self.program.state.value(),
            arguments: settings::arguments(&self.args.state.value())?,
            directory: self.directory.state.value(),
        };
        p.validate()?;
        self.draft.borrow_mut().profiles[self.selected.get()] = p;
        Ok(())
    }
    fn settings(&self) -> Result<Settings, String> {
        self.flush()?;
        let mut s = self.draft.borrow().clone();
        s.font_size = self.font.get();
        s.scrollback = self.history.state.value().parse().map_err(|_| {
            self.language.text(
                "Enter a whole-number scrollback limit.",
                "履歴の上限は整数で入力してください。",
            )
        })?;
        s.palette = self.palette.value.get();
        s.cursor = self.cursor.value.get();
        s.copy_on_select = self.copy.get();
        s.confirm_close = self.confirm.get();
        s.validate()?;
        Ok(s)
    }
}
struct PaletteEntry {
    action: Action,
    english: Cow<'static, str>,
    japanese: Cow<'static, str>,
    shortcut: &'static str,
}

pub(crate) struct Core {
    language: Language,
    #[cfg(target_os = "mochios")]
    pub consent: RefCell<crate::consent::Presenter>,
    pub workspace: RefCell<Workspace>,
    pending: Rc<Cell<Option<Action>>>,
    buttons: RefCell<BTreeMap<(Action, u8), ButtonInteractionState>>,
    toolbar: ActionToolbarState<Action>,
    window: WindowId,
    windows: std::rc::Weak<crate::Windows>,
    panel: Cell<Panel>,
    find_visible: Cell<bool>,
    find: Field,
    palette_query: Field,
    palette_scroll: ScrollState,
    palette_index: Cell<usize>,
    palette_last_query: RefCell<String>,

    editor: RefCell<Option<Editor>>,
    notice: RefCell<String>,
    pending_paste: RefCell<Option<(u64, String)>>,
    context: RefCell<Option<(u64, u64, Vec<Action>)>>,
    drag: RefCell<Option<(Vec<bool>, bool, Rect)>>,
    pub next_poll: Cell<Option<Instant>>,
    last_activity: Cell<Instant>,
    pub exit_confirmed: Cell<bool>,
    focused: Cell<bool>,
    next_context: Cell<u64>,
}
impl Core {
    pub fn for_window(
        window: WindowId,
        windows: std::rc::Weak<crate::Windows>,
        settings: Settings,
        profile: usize,
        warning: Option<String>,
    ) -> Rc<Self> {
        Self::build(
            window,
            windows,
            settings,
            profile,
            warning,
            Language::current(),
        )
    }

    #[cfg(test)]
    fn with_language(language: Language) -> Rc<Self> {
        Self::build(
            WindowId::PRIMARY,
            Default::default(),
            Settings::default(),
            0,
            None,
            language,
        )
    }

    fn build(
        window: WindowId,
        windows: std::rc::Weak<crate::Windows>,
        settings: Settings,
        profile: usize,
        warning: Option<String>,
        language: Language,
    ) -> Rc<Self> {
        Rc::new(Self {
            language,
            #[cfg(target_os = "mochios")]
            consent: RefCell::new(crate::consent::Presenter::new()),
            workspace: RefCell::new(Workspace::with_profile(settings, profile)),
            pending: Rc::new(Cell::new(None)),
            buttons: RefCell::new(BTreeMap::new()),
            toolbar: ActionToolbarState::new(),
            window,
            windows,
            panel: Cell::new(Panel::None),
            find_visible: Cell::new(false),
            find: Field::new(language.text("Find in scrollback", "履歴を検索")),
            palette_query: Field::new(language.text(
                "Search commands or profiles",
                "コマンドやプロファイルを検索",
            )),
            palette_scroll: ScrollState::new(),
            palette_index: Cell::new(0),
            palette_last_query: RefCell::new(String::new()),

            editor: RefCell::new(None),
            notice: RefCell::new(warning.unwrap_or_default()),
            pending_paste: RefCell::new(None),
            context: RefCell::new(None),
            drag: RefCell::new(None),
            next_poll: Cell::new(None),
            last_activity: Cell::new(Instant::now()),
            exit_confirmed: Cell::new(false),
            focused: Cell::new(true),
            next_context: Cell::new(0x5445_0000),
        })
    }
    pub fn window_title(&self) -> String {
        self.selected()
            .map(|p| p.session.borrow().window_title())
            .unwrap_or_else(|| self.language.text("Terminal", "ターミナル").into())
    }

    fn check_capacity(&self) -> Result<(), String> {
        if let Some(windows) = self.windows.upgrade()
            && windows
                .borrow()
                .values()
                .map(|c| c.workspace.borrow().all().len())
                .sum::<usize>()
                >= crate::workspace::MAX_SESSIONS
        {
            return Err(self
                .language
                .text(
                    "Close a session before opening another.",
                    "新しく開く前にセッションを閉じてください。",
                )
                .into());
        }
        Ok(())
    }
    fn open_window(&self, index: usize) -> Result<(), String> {
        self.check_capacity()?;
        let windows = self.windows.upgrade().ok_or("No window host")?;
        let settings = self.workspace.borrow().settings.borrow().clone();
        settings
            .profiles
            .get(index)
            .ok_or("Profile no longer exists")?
            .validate()?;
        let mut registry = windows.borrow_mut();
        let id = viewkit::request_new_window();
        registry.insert(
            id,
            Self::build(
                id,
                self.windows.clone(),
                settings,
                index,
                None,
                self.language,
            ),
        );
        Ok(())
    }

    fn interaction(&self, a: Action, place: u8) -> ButtonInteractionState {
        self.buttons
            .borrow_mut()
            .entry((a, place))
            .or_default()
            .clone()
    }
    fn button(&self, label: &str, a: Action) -> Button {
        let pending = self.pending.clone();
        Button::with_interaction_and_label(self.interaction(a.clone(), 0), label)
            .on_click(move || pending.set(Some(a.clone())))
    }

    pub fn queue(&self, a: Action) {
        self.pending.set(Some(a));
    }
    pub fn request_close(&self) -> bool {
        #[cfg(target_os = "mochios")]
        self.consent.borrow_mut().withdraw();
        if self.exit_confirmed.get()
            || !self.workspace.borrow().settings.borrow().confirm_close
            || !self
                .workspace
                .borrow()
                .all()
                .iter()
                .any(|p| p.session.borrow().running())
        {
            return true;
        }
        self.pending_paste.borrow_mut().take();
        self.panel.set(Panel::CloseWindow);
        false
    }
    fn selected(&self) -> Option<Rc<crate::workspace::Pane>> {
        self.workspace.borrow().selected()
    }
    pub fn poll(&self) -> bool {
        let mut running = false;
        let mut changed = false;
        for pane in self.workspace.borrow().all() {
            let mut session = pane.session.borrow_mut();
            changed |= session.poll();
            running |= session.needs_poll();
            if session.buffer.take_bell() {
                *self.notice.borrow_mut() = self.language.text("Bell in a terminal session", "ターミナルでベルが鳴りました。").into();
                changed = true;
            }
        }

        #[cfg(target_os = "mochios")]
        {
            let mut consent = self.consent.borrow_mut();
            let previous = consent.presentation_state();
            consent.poll(
                self.selected(),
                self.focused.get()
                    && self.panel.get() == Panel::None
                    && !self.find.state.is_focused(),
            );
            changed |= previous != consent.presentation_state();
            if let Some(message) = consent.take_notice() {
                *self.notice.borrow_mut() = message;
                changed = true;
            }
        }

        let now = Instant::now();
        if changed {
            self.last_activity.set(now);
        }
        self.next_poll.set(running.then(|| {
            let active = now.duration_since(self.last_activity.get()) < Duration::from_secs(1);
            now + Duration::from_millis(if active { 16 } else { 80 })
        }));
        changed
    }

    fn apply(&self) {
        let Some(action) = self.pending.take() else {
            return;
        };
        self.last_activity.set(Instant::now());
        let result = (|| -> Result<(), String> {
            match action {
                Action::New(index) => {
                    self.panel.set(Panel::None);
                    self.open_window(index)?;
                }
                Action::Split(horizontal) => {
                    self.panel.set(Panel::None);
                    self.check_capacity()?;
                    self.workspace.borrow_mut().split(horizontal)?;
                }
                Action::NextPane => {
                    self.panel.set(Panel::None);
                    self.workspace.borrow_mut().focus_next();
                }
                Action::Close => {
                    self.panel.set(Panel::None);
                    let w = self.workspace.borrow();
                    if w.all().len() <= 1 {
                        viewkit::request_close_window(self.window);
                    } else if w.settings.borrow().confirm_close
                        && w.selected().is_some_and(|p| p.session.borrow().running())
                    {
                        self.panel.set(Panel::ClosePane);
                    } else {
                        drop(w);
                        self.workspace.borrow_mut().close_pane();
                    }
                }
                Action::Confirm => {
                    match self.panel.get() {
                        Panel::Paste => {
                            // The confirmation is consumed even if the PTY has gone away.
                            self.panel.set(Panel::None);
                            if let Some((id, text)) = self.pending_paste.borrow_mut().take() {
                                self.paste_into(id, &text)?;
                            }
                        }
                        Panel::ClosePane => self.workspace.borrow_mut().close_pane(),
                        Panel::CloseWindow => {
                            self.exit_confirmed.set(true);
                            viewkit::request_close_window(self.window);
                        }
                        _ => {}
                    }
                    self.panel.set(Panel::None);
                }
                Action::Cancel => {
                    self.pending_paste.borrow_mut().take();
                    self.panel.set(Panel::None);
                    self.editor.borrow_mut().take();
                    self.palette_query.state.set_focused(false);
                }

                Action::Find => {
                    self.find_visible.set(!self.find_visible.get());
                    self.find.state.set_focused(self.find_visible.get());
                    self.panel.set(Panel::None);
                }
                Action::Search(previous) => {
                    if let Some(pane) = self.selected() {
                        let found = pane
                            .session
                            .borrow_mut()
                            .buffer
                            .find(&self.find.state.value(), previous);
                        pane.view.highlight.set(found);
                        *self.notice.borrow_mut() = if found.is_some() {
                            self.language.text("Match found in scrollback", "履歴に一致する文字列があります。").into()
                        } else {
                            self.language.text("No matching text", "一致する文字列がありません。").into()
                        };
                    }
                }
                Action::Copy => {
                    if let Some(p) = self.selected() {
                        p.view.copy();
                    }
                    self.panel.set(Panel::None);
                }
                Action::Paste => {
                    let text = viewkit::platform::clipboard::text()
                        .ok_or(self.language.text("No text is available in the session clipboard.", "クリップボードにテキストがありません。"))?;
                    self.prepare_paste(text)?;
                }
                Action::SelectAll => {
                    if let Some(p) = self.selected() {
                        p.view.select_all();
                    }
                    self.panel.set(Panel::None);
                }
                Action::Clear => {
                    if let Some(p) = self.selected() {
                        p.view.clear_selection();
                        p.session.borrow_mut().buffer.clear();
                    }
                    self.panel.set(Panel::None);
                }
                Action::Zoom(change) => {
                    let settings = self.workspace.borrow().settings.clone();
                    let mut s = settings.borrow_mut();
                    s.font_size = if change == 0 {
                        ui_size::FIXED_FONT
                    } else {
                        (s.font_size + change as f32).clamp(ui_size::MIN_FONT, ui_size::MAX_FONT)
                    };
                }
                Action::Commands => {
                    self.panel.set(Panel::Commands);
                    self.palette_query.state.set_value("");
                    self.palette_query.state.set_focused(true);
                    self.palette_scroll.reset();
                    self.palette_index.set(0);
                }
                Action::Settings => {
                    self.notice.borrow_mut().clear();
                    let s = self.workspace.borrow().settings.borrow().clone();
                    self.editor.replace(Some(Editor::new(s, self.language)));
                    self.panel.set(Panel::Settings);
                }
                Action::SaveSettings => {
                    let settings = self
                        .editor
                        .borrow()
                        .as_ref()
                        .ok_or("Settings are not open")?
                        .settings()?;
                    settings.save_to(&Settings::path())?;
                    if let Some(windows) = self.windows.upgrade() {
                        for core in windows.borrow().values() {
                            *core.workspace.borrow().settings.borrow_mut() = settings.clone();
                        }
                    } else {
                        *self.workspace.borrow().settings.borrow_mut() = settings;
                    }
                    self.editor.borrow_mut().take();
                    self.panel.set(Panel::None);
                    *self.notice.borrow_mut() =
                        self.language.text("Settings saved. Profiles and scrollback limits apply to new sessions.", "設定を保存しました。プロファイルと履歴の上限は次のセッションから適用されます。")
                            .into();
                }
                Action::EditProfile(index) => {
                    let e = self.editor.borrow();
                    let e = e.as_ref().ok_or("Settings are not open")?;
                    e.flush()?;
                    if index < e.draft.borrow().profiles.len() {
                        e.load_profile(index);
                    }
                }
                Action::AddProfile => {
                    let e = self.editor.borrow();
                    let e = e.as_ref().ok_or("Settings are not open")?;
                    e.flush()?;
                    let mut draft = e.draft.borrow_mut();
                    if draft.profiles.len() >= 12 {
                        return Err("A maximum of 12 profiles is supported.".into());
                    }
                    let index = draft.profiles.len();
                    let mut p = Profile::default();
                    p.name = format!("Shell {}", index + 1);
                    draft.profiles.push(p);
                    drop(draft);
                    e.load_profile(index);
                }
                Action::RemoveProfile => {
                    let e = self.editor.borrow();
                    let e = e.as_ref().ok_or("Settings are not open")?;
                    let mut draft = e.draft.borrow_mut();
                    if draft.profiles.len() <= 1 {
                        return Err("Keep at least one profile.".into());
                    }
                    let index = e.selected.get();
                    draft.profiles.remove(index);
                    draft.default_profile = if draft.default_profile == index {
                        0
                    } else if draft.default_profile > index {
                        draft.default_profile - 1
                    } else {
                        draft.default_profile
                    };
                    drop(draft);
                    e.load_profile(0);
                }
                Action::DefaultProfile => {
                    let e = self.editor.borrow();
                    let e = e.as_ref().ok_or("Settings are not open")?;
                    e.draft.borrow_mut().default_profile = e.selected.get();
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            *self.notice.borrow_mut() = error;
        }
    }
    fn paste_into(&self, id: u64, text: &str) -> Result<(), String> {
        let pane = self.selected().filter(|pane| pane.id == id).ok_or_else(|| {
            self.language.text(
                "The original pane is no longer active. Nothing was pasted.",
                "貼り付け先のペインが変わったため、貼り付けを中止しました。",
            )
        })?;
        if !pane.session.borrow_mut().paste(text) {
            return Err(self.language.text(
                "The session could not accept the paste.",
                "セッションに貼り付けられませんでした。",
            ).into());
        }
        self.notice.borrow_mut().clear();
        Ok(())
    }

    fn prepare_paste(&self, text: String) -> Result<(), String> {
        self.pending_paste.borrow_mut().take();
        self.panel.set(Panel::None);
        if text.len() > crate::session::MAX_PASTE_BYTES {
            return Err(self.language.text(
                "Paste is limited to 60,000 bytes. Use a file for larger input.",
                "一度に貼り付けられるのは60,000バイトまでです。大きな内容はファイルを使ってください。",
            ).into());
        }
        let pane = self.selected().ok_or_else(|| {
            self.language.text("No active pane.", "貼り付け先のペインがありません。")
        })?;
        if text.contains(['\n', '\r']) {
            self.pending_paste.replace(Some((pane.id, text)));
            self.panel.set(Panel::Paste);
            return Ok(());
        }
        self.paste_into(pane.id, &text)
    }
    fn filtered_commands(&self) -> Vec<(Action, String, String)> {
        let query = self.palette_query.state.value().to_lowercase();
        if *self.palette_last_query.borrow() != query {
            self.palette_last_query.replace(query.clone());
            self.palette_index.set(0);
            self.palette_scroll.reset();
        }
        self.command_entries()
            .into_iter()
            .filter_map(|entry| {
                let label = self.language.text(&entry.english, &entry.japanese);
                (label.to_lowercase().contains(&query)
                    || entry.english.to_lowercase().contains(&query))
                .then(|| (entry.action, label.to_owned(), entry.shortcut.to_owned()))
            })
            .collect()
    }

    fn command_entries(&self) -> Vec<PaletteEntry> {
        let default_profile = self.workspace.borrow().settings.borrow().default_profile;
        let mut commands: Vec<_> = [
            (
                Action::New(default_profile),
                "New window",
                "新しいウィンドウ",
                "Ctrl+Shift+N",
            ),
            (
                Action::Close,
                "Close pane or window",
                "ペインまたはウィンドウを閉じる",
                "Ctrl+Shift+W",
            ),
            (
                Action::Find,
                "Find in scrollback",
                "履歴を検索",
                "Ctrl+Shift+F",
            ),
            (
                Action::Copy,
                "Copy selection",
                "選択範囲をコピー",
                "Ctrl+Shift+C",
            ),
            (Action::Paste, "Paste", "貼り付け", "Ctrl+Shift+V"),
            (
                Action::SelectAll,
                "Select visible output",
                "表示中の出力を選択",
                "Ctrl+Shift+A",
            ),
            (
                Action::Clear,
                "Clear screen and scrollback",
                "画面と履歴を消去",
                "Ctrl+Shift+K",
            ),
            (
                Action::Zoom(1),
                "Increase text size",
                "文字を大きくする",
                "Ctrl++",
            ),
            (
                Action::Zoom(-1),
                "Decrease text size",
                "文字を小さくする",
                "Ctrl+-",
            ),
            (
                Action::Zoom(0),
                "Reset text size",
                "文字サイズを元に戻す",
                "Ctrl+0",
            ),
            (
                Action::Split(true),
                "Split left and right",
                "左右に分割",
                "Ctrl+Shift+D",
            ),
            (
                Action::Split(false),
                "Split above and below",
                "上下に分割",
                "Ctrl+Shift+E",
            ),
            (Action::NextPane, "Next pane", "次のペイン", ""),
            (
                Action::Settings,
                "Settings and profiles",
                "設定とプロファイル",
                "Ctrl+,",
            ),
        ]
        .into_iter()
        .map(|(action, english, japanese, shortcut)| PaletteEntry {
            action,
            english: english.into(),
            japanese: japanese.into(),
            shortcut,
        })
        .collect();
        for (index, profile) in self
            .workspace
            .borrow()
            .settings
            .borrow()
            .profiles
            .iter()
            .enumerate()
        {
            commands.push(PaletteEntry {
                action: Action::New(index),
                english: format!("New window: {}", profile.name).into(),
                japanese: format!("新しいウィンドウ：{}", profile.name).into(),
                shortcut: "",
            });
        }
        commands
    }

    fn finder(&self) -> VStack {
        VStack::new()
            .alignment(StackAlignment::Stretch)
            .gap(StackGap::Small)
            .child(self.find.view.clone())
            .child(
                HStack::new()
                    .alignment(StackAlignment::Center)
                    .gap(StackGap::Small)
                    .child(
                        self.button(self.language.text("Previous", "前へ"), Action::Search(true)),
                    )
                    .child(self.button(self.language.text("Next", "次へ"), Action::Search(false)))
                    .child(Spacer::new())
                    .child(self.button(
                        self.language.text("Close Find", "検索を閉じる"),
                        Action::Find,
                    )),
            )
    }
    fn settings_page(&self) -> Box<dyn View> {
        let slot = self.editor.borrow();
        let Some(e) = slot.as_ref() else {
            return Box::new(Text::body(
                self.language
                    .text("Settings are not available.", "設定を開けません。"),
            ));
        };
        let names: Vec<_> = e
            .draft
            .borrow()
            .profiles
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let index = e.selected.get();
        let picker = if let Some((old, old_index, picker)) = e.profile_picker.borrow().as_ref() {
            if *old == names && *old_index == index {
                Some(picker.clone())
            } else {
                None
            }
        } else {
            None
        };
        let picker = picker.unwrap_or_else(|| {
            let mut picker = Picker::new(&names[index]);
            for (i, name) in names.iter().enumerate() {
                let pending = self.pending.clone();
                picker = picker.option(name, move || pending.set(Some(Action::EditProfile(i))));
            }
            let picker = Rc::new(picker);
            e.profile_picker
                .replace(Some((names, index, picker.clone())));
            picker
        });
        let mut rows=VStack::new().alignment(StackAlignment::Stretch).gap(StackGap::Large)
            .child(Text::styled(self.language.text("Settings", "設定"),TextRole::TitleSmall))
            .child(Text::caption(self.language.text("Save to apply appearance changes. Shell profiles and scrollback apply to new sessions.", "外観の変更は保存後に反映されます。プロファイルと履歴の設定は新しいセッションに適用されます。")))
            .child(SettingsSection::new(self.language.text("Appearance", "外観")).grouped()
                .row(SettingsRow::new(self.language.text("Text size", "文字サイズ"),Slider::with_interaction(e.font.binding(),e.font_interaction.clone()).range(ui_size::MIN_FONT..=ui_size::MAX_FONT).step(1.0)).compact())
                .row(SettingsRow::new(self.language.text("Color scheme", "配色"),ChoiceView(e.palette.clone())).compact())
                .row(SettingsRow::new(self.language.text("Cursor", "カーソル"),ChoiceView(e.cursor.clone())).compact())
                .row(SettingsRow::new(self.language.text("Scrollback lines", "履歴に残す行数"),e.history.view.clone()).compact())
                .row(SettingsRow::new(self.language.text("Copy on selection", "選択時にコピー"),Switch::with_interaction(e.copy.binding(),e.copy_interaction.clone())).compact())
                .row(SettingsRow::new(self.language.text("Confirm closing running sessions", "実行中のセッションを閉じる前に確認する"),Switch::with_interaction(e.confirm.binding(),e.confirm_interaction.clone())).compact()))
            .child(SettingsSection::new(self.language.text("Profiles", "プロファイル")).grouped()
                .row(SettingsRow::new(self.language.text("Edit profile", "プロファイルを編集"),picker).compact())
                .row(SettingsRow::new(self.language.text("Name", "名前"),e.name.view.clone().layout().width(Theme::current().layout.form_width * 0.6)).compact())
                .row(SettingsRow::new(self.language.text("Executable", "実行ファイル"),e.program.view.clone().layout().width(Theme::current().layout.form_width * 0.6)).compact())
                .row(SettingsRow::new(self.language.text("Arguments", "引数"),e.args.view.clone().layout().width(Theme::current().layout.form_width * 0.6)).description(self.language.text("Quotes group arguments. No shell expansion is performed.", "引用符で引数をまとめます。シェルによる展開は行われません。")).compact()));
        #[cfg(target_os = "linux")]
        {
            rows = rows.child(
                SettingsRow::new(
                    self.language.text("Starting directory", "開始ディレクトリ"),
                    e.directory
                        .view
                        .clone()
                        .layout()
                        .width(Theme::current().layout.form_width * 0.6),
                )
                .description(self.language.text(
                    "Leave empty to inherit.",
                    "空欄にすると現在のディレクトリを引き継ぎます。",
                ))
                .compact(),
            );
        }
        if !self.notice.borrow().is_empty() {
            rows = rows.child(Text::body(self.notice.borrow().clone()));
        }
        rows = rows
            .child(
                HStack::new()
                    .gap(StackGap::Small)
                    .child(self.button(
                        self.language.text("Add Profile", "プロファイルを追加"),
                        Action::AddProfile,
                    ))
                    .child(self.button(
                        self.language.text("Set as Default", "既定にする"),
                        Action::DefaultProfile,
                    ))
                    .child(
                        self.button(
                            self.language.text("Remove Profile", "プロファイルを削除"),
                            Action::RemoveProfile,
                        )
                        .enabled(e.draft.borrow().profiles.len() > 1),
                    ),
            )
            .child(Text::caption(format!(
                "{}{}",
                self.language
                    .text("Default profile: ", "既定のプロファイル："),
                e.draft.borrow().profiles[e.draft.borrow().default_profile].name
            )));
        Box::new(
            VStack::new()
                .alignment(StackAlignment::Stretch)
                .gap(StackGap::None)
                .child(Toolbar::new(
                    ActionToolbar::new(self.toolbar.clone())
                        .title(self.language.text("Settings", "設定"))
                        .leading(
                            Action::Cancel,
                            self.button(self.language.text("Cancel", "キャンセル"), Action::Cancel),
                        )
                        .trailing(
                            Action::SaveSettings,
                            self.button(self.language.text("Save", "保存"), Action::SaveSettings),
                        ),
                ))
                .child(
                    Surface::pane()
                        .content(
                            Scroll::new(e.scroll.clone())
                                .content(ContentArea::pane(Form::new(rows))),
                        )
                        .layout()
                        .flex_grow(1.0)
                        .flex_shrink(1.0),
                )
                .child(
                    Padding::all(Theme::current().spacing.small)
                        .content(Text::caption(self.notice.borrow().clone()).single_line(true)),
                ),
        )
    }
    fn dialog(&self) -> Dialog<VStack> {
        let panel = self.panel.get();
        let mut content = VStack::new()
            .alignment(StackAlignment::Stretch)
            .gap(StackGap::Medium);
        if panel == Panel::Commands {
            let mut list = List::new();
            let matches = self.filtered_commands();
            let empty = matches.is_empty();
            for (index, (action, label, shortcut)) in matches.into_iter().enumerate() {
                let pending = self.pending.clone();
                list = list.row(
                    ListRow::with_interaction(self.interaction(action.clone(), 1), label)
                        .selected(index == self.palette_index.get())
                        .trailing(shortcut)
                        .on_select(move || pending.set(Some(action.clone())))
                        .layout()
                        .height(Theme::current().layout.settings_row_height),
                );
            }
            content = content
                .child(Text::styled(
                    self.language.text("Commands", "コマンド"),
                    TextRole::TitleSmall,
                ))
                .child(Text::caption(if empty {
                    self.language.text(
                        "No commands match your search.",
                        "一致するコマンドはありません。",
                    )
                } else {
                    self.language.text(
                        "↑↓ choose · Enter run · Esc close",
                        "↑↓ 選択 · Enter 実行 · Esc 閉じる",
                    )
                }))
                .child(self.palette_query.view.clone())
                .child(
                    Scroll::new(self.palette_scroll.clone())
                        .content(
                            Padding::only(0.0, Theme::current().spacing.medium, 0.0, 0.0)
                                .content(list),
                        )
                        .layout()
                        .flex_grow(1.0)
                        .flex_shrink(1.0),
                )
                .child(self.button(self.language.text("Close", "閉じる"), Action::Cancel));
        } else if panel == Panel::Paste {
            content = content.child(Text::styled(self.language.text("Paste multiple lines?", "複数行を貼り付けますか？"),TextRole::TitleSmall))
                .child(Text::body(self.language.text("This text contains line breaks and may run commands immediately in your shell. Paste only text you trust.", "改行を含むため、貼り付けるとシェルでコマンドがすぐに実行される可能性があります。信頼できる内容だけを貼り付けてください。")))
                .child(HStack::new().gap(StackGap::Small).child(self.button(self.language.text("Cancel", "キャンセル"),Action::Cancel)).child(self.button(self.language.text("Paste", "貼り付け"),Action::Confirm)));
        } else {
            content=content.child(Text::styled(if panel==Panel::CloseWindow {self.language.text("Close this window?", "このウィンドウを閉じますか？")} else {self.language.text("Close this pane?", "このペインを閉じますか？")},TextRole::TitleSmall)).child(Text::body(if panel==Panel::CloseWindow {self.language.text("This will end all sessions in this window. Other windows will stay open.", "このウィンドウのセッションをすべて終了します。他のウィンドウは開いたままになります。")} else {self.language.text("The process running in this pane will be terminated. Terminal output is not restored after closing.", "このペインで実行中の処理が終了します。閉じた後に出力を復元することはできません。")}))
            .child(HStack::new().gap(StackGap::Small).child(self.button(self.language.text("Cancel", "キャンセル"),Action::Cancel)).child(self.button(self.language.text("Close", "閉じる"),Action::Confirm).style(ButtonStyle::Danger)));
        }
        Dialog::new()
            .accessibility_label(if panel == Panel::Commands {
                self.language
                    .text("Terminal commands", "ターミナルのコマンド")
            } else {
                self.language
                    .text("Terminal confirmation", "ターミナルの確認")
            })
            .content(content)
    }
}

#[derive(Clone)]
pub(crate) struct TerminalUi {
    pub core: Rc<Core>,
}
#[derive(Clone, Copy)]
struct Frames {
    find: Option<Rect>,
    body: Rect,
    status: Rect,
}
impl TerminalUi {
    fn frames(&self, b: Rect, c: &mut MeasureContext<'_>) -> Frames {
        let status = if !self.core.notice.borrow().is_empty() || self.core.find_visible.get() {
            c.theme.layout.status_bar_height.min(b.size.height.max(0.0))
        } else {
            0.0
        };
        let find_height = if self.core.find_visible.get() {
            Toolbar::new(self.core.finder())
                .measure(
                    Constraints::loose(Size::new(b.size.width, b.size.height)),
                    c,
                )
                .height
                .min((b.size.height - status).max(0.0))
        } else {
            0.0
        };
        Frames {
            find: self
                .core
                .find_visible
                .get()
                .then(|| Rect::new(b.origin.x, b.origin.y, b.size.width, find_height)),
            body: Rect::new(
                b.origin.x,
                b.origin.y + find_height,
                b.size.width,
                (b.size.height - find_height - status).max(0.0),
            ),
            status: Rect::new(
                b.origin.x,
                b.origin.y + b.size.height - status,
                b.size.width,
                status,
            ),
        }
    }
    fn modal_bounds(&self, b: Rect) -> Rect {
        let height = if self.core.panel.get() == Panel::Commands {
            (b.size.height - ui_size::PANEL_VERTICAL_INSET * 2.0)
                .clamp(0.0, ui_size::PANEL_MAX_HEIGHT)
        } else {
            let height = if matches!(self.core.panel.get(), Panel::ClosePane | Panel::CloseWindow) {
                let theme = Theme::current();
                theme.dialog.padding * 2.0
                    + theme.spacing.medium * 2.0
                    + theme.typography.title_small.line_height
                    + theme.typography.body.line_height * 3.0
                    + theme.layout.control_height
            } else {
                ui_size::PANEL_MIN_HEIGHT
            };
            height.min((b.size.height - ui_size::PANEL_INSET * 2.0).max(0.0))
        };
        let width = (b.size.width - ui_size::PANEL_INSET * 2.0).clamp(0.0, ui_size::PANEL_WIDTH);
        Rect::new(
            b.origin.x + (b.size.width - width) * 0.5,
            b.origin.y + (b.size.height - height) * 0.5,
            width,
            height,
        )
    }
    fn terminal_bounds(b: Rect, split: bool, theme: &Theme) -> Rect {
        let header = if split {
            theme.controls.small_height.min(b.size.height)
        } else {
            0.0
        };
        Rect::new(
            b.origin.x,
            b.origin.y + header,
            b.size.width,
            (b.size.height - header).max(0.0),
        )
    }
    fn key(&self, key: Key, m: KeyModifiers) -> Option<Action> {
        if m.shortcut() {
            match key {
                Key::Character(c) => {
                    let c = c.to_ascii_lowercase();
                    return match (c, m.shift(), m.alt()) {
                        ('n', true, _) => Some(Action::New(
                            self.core
                                .workspace
                                .borrow()
                                .settings
                                .borrow()
                                .default_profile,
                        )),
                        ('w', true, _) => Some(Action::Close),
                        ('d', true, _) => Some(Action::Split(true)),
                        ('e', true, _) => Some(Action::Split(false)),
                        ('p', true, _) => Some(Action::Commands),
                        ('f', true, _) => Some(Action::Find),
                        ('c', true, _) => Some(Action::Copy),
                        ('v', true, _) => Some(Action::Paste),
                        ('a', true, _) => Some(Action::SelectAll),
                        ('k', true, _) => Some(Action::Clear),
                        (',', _, _) => Some(Action::Settings),
                        ('+' | '=', _, _) => Some(Action::Zoom(1)),
                        ('-', _, _) => Some(Action::Zoom(-1)),
                        ('0', _, _) => Some(Action::Zoom(0)),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        None
    }
}
impl View for TerminalUi {
    fn measure(&self, c: Constraints, _: &mut MeasureContext<'_>) -> Size {
        c.constrain(c.maximum)
    }
    fn paint(&self, b: Rect, c: &mut PaintContext<'_>) {
        self.core.apply();
        self.core.poll();

        if self.core.panel.get() == Panel::Settings {
            Surface::app()
                .content(self.core.settings_page())
                .paint(b, c);
            return;
        }
        let frames = self.frames(
            b,
            &mut MeasureContext {
                theme: c.theme,
                typography: c.typography,
                text_measurer: c.text_measurer,
            },
        );
        Surface::app().paint(b, c);
        if let Some(find) = frames.find {
            Toolbar::new(self.core.finder()).paint(find, c);
        }
        #[cfg(target_os = "mochios")]
        if self.core.consent.borrow().paint(frames.body, c) {
            return;
        }
        let w = self.core.workspace.borrow();
        let active = Some(w.active);
        let pane_frames = w.frames(frames.body, c.theme.spacing.extra_small);
        let split = pane_frames.len() > 1;

        for (pane, frame) in pane_frames {
            pane.view.focused.set(
                active == Some(pane.id)
                    && self.core.panel.get() == Panel::None
                    && !self.core.find.state.is_focused(),
            );
            if split {
                Surface::sidebar().paint(
                    Rect::new(
                        frame.origin.x,
                        frame.origin.y,
                        frame.size.width,
                        c.theme.controls.small_height,
                    ),
                    c,
                );
                Text::caption(format!(
                    "{}{}",
                    if active == Some(pane.id) { "● " } else { "" },
                    pane.session.borrow().window_title()
                ))
                .single_line(true)
                .paint(
                    Rect::new(
                        frame.origin.x + c.theme.spacing.small,
                        frame.origin.y,
                        (frame.size.width - c.theme.spacing.small * 2.0).max(0.0),
                        c.theme.controls.small_height,
                    ),
                    c,
                );
            }
            let terminal = Self::terminal_bounds(frame, split, c.theme);
            Surface::pane()
                .in_container(b)
                .content(pane.view.clone())
                .paint(terminal, c);
        }
        drop(w);
        let status = if !self.core.notice.borrow().is_empty() {
            self.core.notice.borrow().clone()
        } else if self.core.find_visible.get() {
            "Enter: search · Shift+Enter: previous · Esc: close find".into()
        } else if let Some(p) = self.core.selected() {
            let session = p.session.borrow();
            let (rows, cols) = session.buffer.screen().size();
            format!(
                "{} · {} × {} · {} · Ctrl+Shift+P: commands",
                session.profile.name,
                cols,
                rows,
                if session.running() {
                    "Running"
                } else {
                    "Exited"
                }
            )
        } else {
            "Ctrl+Shift+N: new window · Ctrl+Shift+P: commands".into()
        };
        Surface::sidebar()
            .content(
                Padding::symmetric(c.theme.spacing.large, 0.0)
                    .content(Text::caption(status).single_line(true)),
            )
            .paint(frames.status, c);
        if self.core.panel.get() != Panel::None {
            Rectangle::new()
                .color(RectangleColor::Custom(c.theme.shell.scrim))
                .paint(b, c);
            self.core.dialog().paint(self.modal_bounds(b), c);
        }
    }
    fn handle_event(&self, b: Rect, e: &ViewEvent, c: &mut EventContext<'_>) -> EventResult {
        if let ViewEvent::FocusChanged { focused } = e {
            self.core.focused.set(*focused);
            if !focused {
                self.core.drag.borrow_mut().take();
            }
        }
        #[cfg(target_os = "mochios")]
        if self
            .core
            .consent
            .borrow_mut()
            .event(self.frames(b, &mut c.measure_context()).body, e, c)
        {
            c.request_redraw_in(b);
            return EventResult::Consumed;
        }
        if self.core.panel.get() != Panel::None {
            if matches!(
                e,
                ViewEvent::KeyPressed {
                    key: Key::Escape,
                    ..
                }
            ) {
                self.core.queue(Action::Cancel);
            } else if self.core.panel.get() == Panel::Commands
                && matches!(
                    e,
                    ViewEvent::KeyPressed {
                        key: Key::Enter,
                        ..
                    }
                )
            {
                if let Some((action, _, _)) = self
                    .core
                    .filtered_commands()
                    .into_iter()
                    .nth(self.core.palette_index.get())
                {
                    self.core.panel.set(Panel::None);
                    self.core.queue(action);
                }
            } else if self.core.panel.get() == Panel::Commands
                && matches!(
                    e,
                    ViewEvent::KeyPressed {
                        key: Key::ArrowUp | Key::ArrowDown,
                        ..
                    }
                )
            {
                let count = self.core.filtered_commands().len();
                if count > 0 {
                    let previous = matches!(
                        e,
                        ViewEvent::KeyPressed {
                            key: Key::ArrowUp,
                            ..
                        }
                    );
                    let index = (self.core.palette_index.get() as isize
                        + if previous { -1 } else { 1 })
                    .rem_euclid(count as isize) as usize;
                    self.core.palette_index.set(index);
                    let row = c.theme().layout.settings_row_height;
                    let viewport =
                        (self.modal_bounds(b).size.height - ui_size::PANEL_CHROME).max(row);
                    let offset = self.core.palette_scroll.offset_y();
                    if index as f32 * row < offset {
                        self.core.palette_scroll.set_offset(0.0, index as f32 * row);
                    } else if (index + 1) as f32 * row > offset + viewport {
                        self.core
                            .palette_scroll
                            .set_offset(0.0, ((index + 1) as f32 * row - viewport).max(0.0));
                    }
                }
            } else if self.core.panel.get() == Panel::Settings {
                self.core.settings_page().handle_event(b, e, c);
            } else {
                self.core.dialog().handle_event(self.modal_bounds(b), e, c);
            }
            self.core.apply();
            c.request_redraw_in(b);
            return EventResult::Consumed;
        }
        if let ViewEvent::KeyPressed { key, modifiers } = e {
            if *key == Key::Escape && self.core.find_visible.get() {
                self.core.find_visible.set(false);
                self.core.find.state.set_focused(false);
                if let Some(p) = self.core.selected() {
                    p.view.focused.set(true);
                }
                c.request_redraw_in(b);
                return EventResult::Consumed;
            }
            if self.core.find_visible.get()
                && self.core.find.state.is_focused()
                && *key == Key::Enter
            {
                self.core.queue(Action::Search(modifiers.shift()));
                self.core.apply();
                c.request_redraw_in(b);
                return EventResult::Consumed;
            }
            if let Some(action) = self.key(*key, *modifiers) {
                self.core.queue(action);
                self.core.apply();
                c.request_redraw_in(b);
                return EventResult::Consumed;
            }
        }
        let frames = self.frames(b, &mut c.measure_context());
        if let ViewEvent::ContextMenuResult {
            request_id,
            command_id,
        } = e
        {
            if let Some((id, pane, actions)) = self.core.context.borrow_mut().take() {
                if id == *request_id && self.core.workspace.borrow().active == pane {
                    if let Some(action) =
                        command_id.and_then(|id| actions.get(id.saturating_sub(1) as usize))
                    {
                        self.core.queue(action.clone());
                    }
                }
            }
        }
        let mut dividers = vec![];
        {
            let w = self.core.workspace.borrow();
            if !w.zoomed {
                if let Some(root) = w.root.as_ref() {
                    root.dividers(
                        frames.body,
                        c.theme().spacing.extra_small,
                        vec![],
                        &mut dividers,
                    );
                }
            }
        }
        if let ViewEvent::PointerPressed {
            position,
            button: PointerButton::Primary,
        } = e
        {
            if let Some((path, _, horizontal, area)) = dividers
                .iter()
                .find(|(_, divider, _, _)| divider.contains(*position))
            {
                self.core
                    .drag
                    .replace(Some((path.clone(), *horizontal, *area)));
                return EventResult::Consumed;
            }
        }
        if let ViewEvent::PointerMoved { position } = e {
            if let Some((path, horizontal, area)) = self.core.drag.borrow().as_ref() {
                let ratio = if *horizontal {
                    (position.x - area.origin.x) / area.size.width.max(1.0)
                } else {
                    (position.y - area.origin.y) / area.size.height.max(1.0)
                };
                let mut w = self.core.workspace.borrow_mut();

                if let Some(root) = w.root.as_mut() {
                    root.resize_split(path, ratio);
                }
                c.request_redraw_in(frames.body);
                return EventResult::Consumed;
            }
        }
        if matches!(e, ViewEvent::PointerReleased { .. }) {
            self.core.drag.borrow_mut().take();
        }
        let pane_frames = self
            .core
            .workspace
            .borrow()
            .frames(frames.body, c.theme().spacing.extra_small);
        let split = pane_frames.len() > 1;
        if let ViewEvent::PointerPressed { position, button } = e {
            if let Some((pane, _)) = pane_frames
                .iter()
                .find(|(_, frame)| frame.contains(*position))
            {
                self.core.workspace.borrow_mut().active = pane.id;
                self.core.find.state.set_focused(false);
                self.core.notice.borrow_mut().clear();
                if *button == PointerButton::Secondary && !pane.view.reports_mouse(c.modifiers()) {
                    let w = self.core.workspace.borrow();
                    let actions = vec![
                        Action::Copy,
                        Action::Paste,
                        Action::Find,
                        Action::New(w.settings.borrow().default_profile),
                        Action::Split(true),
                        Action::Split(false),
                        Action::Commands,
                        Action::Settings,
                        Action::Close,
                    ];
                    let language = self.core.language;
                    let labels = [
                        language.text("Copy", "コピー"),
                        language.text("Paste", "貼り付け"),
                        language.text("Find…", "検索…"),
                        language.text("New window", "新しいウィンドウ"),
                        language.text("Split left and right", "左右に分割"),
                        language.text("Split above and below", "上下に分割"),
                        language.text("Commands and profiles…", "コマンドとプロファイル…"),
                        language.text("Settings…", "設定…"),
                        if w.all().len() > 1 {
                            language.text("Close pane", "ペインを閉じる")
                        } else {
                            language.text("Close window", "ウィンドウを閉じる")
                        },
                    ];
                    let id = self.core.next_context.get() + 1;
                    self.core.next_context.set(id);
                    self.core.context.replace(Some((id, pane.id, actions)));
                    c.show_context_menu(ContextMenuRequest {
                        request_id: id,
                        position: *position,
                        items: labels
                            .iter()
                            .enumerate()
                            .map(|(i, label)| ContextMenuItem {
                                command_id: i as u32 + 1,
                                label: (*label).into(),
                                enabled: i != 0 || pane.view.selected_text().is_some(),
                                checked: false,
                                destructive: i + 1 == labels.len(),
                                separator: false,
                            })
                            .collect(),
                    });
                    return EventResult::Consumed;
                }
            }
        }
        let keyboard = matches!(
            e,
            ViewEvent::KeyPressed { .. }
                | ViewEvent::KeyReleased { .. }
                | ViewEvent::TextInput { .. }
                | ViewEvent::Backspace
        );
        let mut result = EventResult::Ignored;
        if let Some(find) = frames
            .find
            .filter(|_| !keyboard || self.core.find.state.is_focused())
        {
            result = result.merge(Toolbar::new(self.core.finder()).handle_event(find, e, c));
        }
        let active = self.core.selected().map(|p| p.id);
        for (pane, frame) in pane_frames {
            pane.view
                .focused
                .set(active == Some(pane.id) && !self.core.find.state.is_focused());
            let pointer = e.position().is_some();
            if active == Some(pane.id)
                || pointer
                || matches!(e, ViewEvent::PointerLeft | ViewEvent::FocusChanged { .. })
            {
                result = result.merge(
                    Surface::pane()
                        .in_container(b)
                        .content(pane.view.clone())
                        .handle_event(Self::terminal_bounds(frame, split, c.theme()), e, c),
                );
            }
            if let Some(notice) = pane.view.notice.borrow_mut().take() {
                *self.core.notice.borrow_mut() = notice;
            }
        }
        if matches!(
            e,
            ViewEvent::TextInput { .. } | ViewEvent::KeyPressed { .. } | ViewEvent::Backspace
        ) {
            self.core.last_activity.set(Instant::now());
        }
        self.core.apply();

        c.request_redraw_in(b);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use viewkit::{draw_command::DisplayList, typography::TextMeasurer};
    fn fixture() -> TerminalUi {
        fixture_in(Language::English)
    }

    fn fixture_in(language: Language) -> TerminalUi {
        let core = Core::with_language(language);
        *core.workspace.borrow_mut() = Workspace::new(Settings::default());
        for p in core.workspace.borrow().all() {
            p.session.borrow_mut().suppress_launch();
        }
        TerminalUi { core }
    }

    #[test]
    fn opening_a_profile_creates_an_independent_window_and_close_is_scoped() {
        let mut app = crate::TerminalApp::new();
        let first = app.core(WindowId::PRIMARY);
        *first.workspace.borrow_mut() = Workspace::new(Settings::default());
        let mut profile = Profile::default();
        profile.name = "Second".into();
        first
            .workspace
            .borrow()
            .settings
            .borrow_mut()
            .profiles
            .push(profile);
        first.open_window(1).unwrap();
        let id = *app.windows.borrow().keys().next_back().unwrap();
        assert_ne!(id, WindowId::PRIMARY);
        let second = app.core(id);
        assert!(!Rc::ptr_eq(&first, &second));
        assert_eq!(
            second.selected().unwrap().session.borrow().profile.name,
            "Second"
        );
        second.workspace.borrow_mut().split(false).unwrap();
        assert_eq!(first.workspace.borrow().all().len(), 1);
        assert!(!app.close_requested_for_window(id));
        second.exit_confirmed.set(true);
        assert!(app.close_requested_for_window(id));
        assert_eq!(app.windows.borrow().len(), 1);
        assert!(Rc::ptr_eq(&app.core(WindowId::PRIMARY), &first));
        assert!(first.open_window(99).is_err());
        assert_eq!(app.windows.borrow().len(), 1);
    }

    #[test]
    fn idle_poll_rearms_without_requesting_a_frame() {
        let view = fixture();
        let core = &view.core;
        core.poll();
        assert!(!core.poll());
        assert!(core.next_poll.get().is_some());

        let pane = core.selected().unwrap();
        pane.session.borrow_mut().resize(91, 34);
        assert!(core.poll());
        assert!(!core.poll());

        core.workspace.borrow_mut().root = None;
        assert!(!core.poll());
        assert!(core.next_poll.get().is_none());
    }

    #[test]
    fn japanese_command_search_keeps_english_aliases_and_shortcuts() {
        let v = fixture_in(Language::Japanese);
        for query in ["ウィンドウを閉じる", "close pane"] {
            v.core.palette_query.state.set_value(query);
            let commands = v.core.filtered_commands();
            assert_eq!(
                commands,
                [(
                    Action::Close,
                    "ペインまたはウィンドウを閉じる".into(),
                    "Ctrl+Shift+W".into()
                )]
            );
        }
        v.core.palette_query.state.set_value("新しいウィンドウ");
        assert!(
            v.core
                .filtered_commands()
                .iter()
                .any(|(_, label, shortcut)| label == "新しいウィンドウ"
                    && shortcut == "Ctrl+Shift+N")
        );
    }

    #[test]
    fn localized_setting_labels_keep_existing_palette_and_cursor_keys() {
        let mut saved = Settings::default();
        saved.palette = "Dark".into();
        saved.cursor = "Underline".into();
        let editor = Editor::new(saved, Language::Japanese);
        assert_eq!(
            editor.palette.display_value(&editor.palette.value.get()),
            "ダーク"
        );
        assert_eq!(
            editor.cursor.display_value(&editor.cursor.value.get()),
            "下線"
        );
        let updated = editor.settings().unwrap();
        assert_eq!(updated.palette, "Dark");
        assert_eq!(updated.cursor, "Underline");
    }

    #[test]
    fn single_session_uses_the_full_body_and_window_shortcuts() {
        let ui = fixture();
        let mut text = TextMeasurer::new();
        let theme = Theme::LIGHT;
        let bounds = Rect::new(0., 0., 800., 600.);
        let mut cx = EventContext::new(&theme, &theme.typography, &mut text);
        assert_eq!(ui.frames(bounds, &mut cx.measure_context()).body, bounds);
        let keys = KeyModifiers::from_bits(KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        assert_eq!(ui.key(Key::Character('n'), keys), Some(Action::New(0)));
        assert_eq!(ui.key(Key::Character('t'), keys), None);
        assert_eq!(ui.key(Key::Tab, keys), None);
        ui.core.queue(Action::Split(true));
        ui.core.apply();
        assert_eq!(ui.core.workspace.borrow().all().len(), 2);
        ui.core.queue(Action::Close);
        ui.core.apply();
        assert!(ui.core.panel.get() == Panel::ClosePane);
        ui.core.queue(Action::Confirm);
        ui.core.apply();
        assert_eq!(ui.core.workspace.borrow().all().len(), 1);
    }

    #[test]
    fn chrome_keyboard_does_not_consume_shell_arrows_or_plain_ctrl_c() {
        let v = fixture();
        let b = Rect::new(0., 0., 1040., 700.);
        let t = Theme::LIGHT;
        let mut text = TextMeasurer::new();
        let mut cx = EventContext::new(&t, &t.typography, &mut text);
        assert!(
            v.key(
                Key::Character('c'),
                KeyModifiers::from_bits(KeyModifiers::CONTROL)
            )
            .is_none()
        );
        v.handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::ArrowRight,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert_eq!(v.core.workspace.borrow().all().len(), 1);
        v.handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::Character('f'),
                modifiers: KeyModifiers::from_bits(KeyModifiers::CONTROL | KeyModifiers::SHIFT),
            },
            &mut cx,
        );
        assert!(v.core.find_visible.get());
        v.handle_event(
            b,
            &ViewEvent::TextInput {
                text: "search".into(),
            },
            &mut cx,
        );
        assert_eq!(v.core.find.state.value(), "search");
        v.handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::Escape,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert!(!v.core.find_visible.get());
    }
    #[test]
    fn multiline_paste_waits_for_confirmation_and_is_bound_to_its_original_pane() {
        let v = fixture();
        let c = &v.core;
        let id = c.selected().unwrap().id;
        c.prepare_paste("echo one\necho two".into()).unwrap();
        assert!(c.panel.get() == Panel::Paste);
        assert_eq!(c.pending_paste.borrow().as_ref().unwrap().0, id);
        c.queue(Action::Cancel);
        c.apply();
        assert!(c.pending_paste.borrow().is_none());
        assert!(c.prepare_paste("x".repeat(60001)).is_err());
    }

    #[test]
    fn a_closed_paste_target_dismisses_the_dialog_without_retargeting() {
        let ui = fixture_in(Language::Japanese);
        let core = &ui.core;
        core.workspace.borrow_mut().split(true).unwrap();
        core.prepare_paste("echo one\necho two".into()).unwrap();
        core.workspace.borrow_mut().close_pane();
        core.queue(Action::Confirm);
        core.apply();
        assert!(core.panel.get() == Panel::None);
        assert!(core.pending_paste.borrow().is_none());
        assert!(core.notice.borrow().contains("中止"));
    }

    #[test]
    fn requesting_close_discards_the_pending_clipboard_contents() {
        let ui = fixture();
        let core = &ui.core;
        core.prepare_paste("echo x\n".into()).unwrap();
        assert!(!core.request_close());
        assert!(core.pending_paste.borrow().is_none());
        assert!(core.panel.get() == Panel::CloseWindow);
    }

    #[test]
    fn command_palette_keyboard_selection_runs_the_selected_command() {
        let v = fixture();
        let b = Rect::new(0., 0., 1040., 700.);
        let t = Theme::LIGHT;
        let mut text = TextMeasurer::new();
        let mut cx = EventContext::new(&t, &t.typography, &mut text);
        v.core.queue(Action::Commands);
        v.core.apply();
        v.core.palette_query.state.set_value("Split");
        v.handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::ArrowDown,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert_eq!(v.core.palette_index.get(), 1);
        v.handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::Enter,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert_eq!(v.core.workspace.borrow().all().len(), 2);
    }
    #[test]
    fn native_views_paint_small_large_windows_and_modal_without_borrow_panics() {
        let v = fixture();

        for p in v.core.workspace.borrow().all() {
            let mut s = p.session.borrow_mut();
            s.suppress_launch();
            s.buffer.push_message("\x1b[32mcargo test\x1b[0m 日本語");
        }
        for theme in [Theme::LIGHT, Theme::DARK] {
            for width in [360., 1040.] {
                let b = Rect::new(0., 0., width, 600.);
                for panel in [
                    Panel::None,
                    Panel::Commands,
                    Panel::ClosePane,
                    Panel::Paste,
                    Panel::Settings,
                ] {
                    if panel == Panel::Settings {
                        v.core.queue(Action::Settings);
                        v.core.apply();
                    } else {
                        v.core.panel.set(panel);
                    }
                    let mut list = DisplayList::new();
                    let mut text = TextMeasurer::new();
                    v.paint(
                        b,
                        &mut PaintContext::new(&mut list, &theme, &theme.typography, &mut text),
                    );
                }
            }
        }
    }
}
