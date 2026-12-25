//! Native terminal workspace chrome. PTYs, VT parsing and preferences live outside this module.
use viewkit::theme::component_metrics::editor as ui_size;
use crate::{
    settings::{self, Profile, Settings},
    workspace::Workspace,
};
use appcore::localization::Language;
use appcore::prelude::*;
use appcore::window::{TitleBar, drag_region};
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
    CloseTab,
    CloseTabId(u64),
    Dropdown,
    NextTab(i8),
    MoveTab(i8),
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
    Rename,
    RenameApply,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Commands,
    Settings,
    CloseTab,
    CloseWindow,
    Paste,
    Rename,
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
    fn new(value: &str, options: &'static [(&'static str, &'static str)], language: Language) -> Rc<Self> {
        Rc::new(Self {
            value: State::new(value.into()),
            options,
            language,
            cached: RefCell::new(None),
        })
    }
    fn display_value<'a>(&self, value: &'a str) -> &'a str {
        self.options.iter().find(|(key, _)| *key == value)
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
            picker = picker.option(self.language.text(key, japanese), move || state.set(key.to_owned()));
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
            palette: Choice::new(&settings.palette, &[("System", "システム設定"), ("Light", "ライト"), ("Dark", "ダーク")], language),
            cursor: Choice::new(&settings.cursor, &[("Bar", "縦線"), ("Block", "ブロック"), ("Underline", "下線")], language),
            copy: State::new(settings.copy_on_select),
            confirm: State::new(settings.confirm_close),
            draft: RefCell::new(settings),
            selected: Cell::new(0),
            name: Field::new(language.text("Profile name", "プロファイル名")),
            program: Field::new(language.text("Absolute executable path", "実行ファイルの絶対パス")),
            args: Field::new(language.text("Arguments (quotes supported)", "引数（引用符を使用できます）")),
            directory: Field::new(language.text("Inherit current directory", "現在のディレクトリを引き継ぐ")),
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
        s.scrollback = self
            .history
            .state
            .value()
            .parse()
            .map_err(|_| self.language.text("Enter a whole-number scrollback limit.", "履歴の上限は整数で入力してください。"))?;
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
    icons: RefCell<BTreeMap<Action, IconButtonInteractionState>>,
    open_menu: Cell<bool>,
    close_target: Cell<Option<u64>>,
    tabs: TabsInteractionState,
    tab_selected: State<usize>,
    tab_scroll: ScrollState,
    tab_reveal: Rc<Cell<Option<(usize, usize, u32)>>>,
    caption_bounds: Cell<Option<Rect>>,
    caption_keyboard: Cell<bool>,
    content_bounds: Cell<Option<Rect>>,
    panel: Cell<Panel>,
    find_visible: Cell<bool>,
    find: Field,
    palette_query: Field,
    palette_scroll: ScrollState,
    palette_index: Cell<usize>,
    palette_last_query: RefCell<String>,
    rename: Field,
    editor: RefCell<Option<Editor>>,
    notice: RefCell<String>,
    pending_paste: RefCell<Option<(u64, String)>>,
    context: RefCell<Option<(u64, u64, u64, Vec<Action>)>>,
    drag: RefCell<Option<(Vec<bool>, bool, Rect)>>,
    pub next_poll: Cell<Option<Instant>>,
    last_activity: Cell<Instant>,
    pub exit_confirmed: Cell<bool>,
    focused: Cell<bool>,
    next_context: Cell<u64>,
}
impl Core {
    pub fn new() -> Rc<Self> {
        Self::with_language(Language::current())
    }

    fn with_language(language: Language) -> Rc<Self> {
        let (settings, warning) = Settings::load();
        Rc::new(Self {
            language,
            #[cfg(target_os = "mochios")]
            consent: RefCell::new(crate::consent::Presenter::new()),
            workspace: RefCell::new(Workspace::new(settings)),
            pending: Rc::new(Cell::new(None)),
            buttons: RefCell::new(BTreeMap::new()),
            toolbar: ActionToolbarState::new(),
            icons: RefCell::new(BTreeMap::new()),
            open_menu: Cell::new(false),
            close_target: Cell::new(None),
            tabs: TabsInteractionState::new(),
            tab_selected: State::new(1),
            tab_scroll: ScrollState::new(),
            tab_reveal: Rc::new(Cell::new(None)),
            caption_bounds: Cell::new(None),
            caption_keyboard: Cell::new(false),
            content_bounds: Cell::new(None),
            panel: Cell::new(Panel::None),
            find_visible: Cell::new(false),
            find: Field::new(language.text("Find in scrollback", "履歴を検索")),
            palette_query: Field::new(language.text("Search commands or profiles", "コマンドやプロファイルを検索")),
            palette_scroll: ScrollState::new(),
            palette_index: Cell::new(0),
            palette_last_query: RefCell::new(String::new()),
            rename: Field::new(language.text("Tab name (empty restores process title)", "タブ名（空欄にすると元のタイトルに戻ります）")),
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
    pub(crate) fn display_title(&self) -> &'static str {
        self.language.text("Terminal", "ターミナル")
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
    fn icon(&self, symbol: SymbolName, label: &str, action: Action) -> IconButton {
        let state = self
            .icons
            .borrow_mut()
            .entry(action.clone())
            .or_default()
            .clone();
        let pending = self.pending.clone();
        IconButton::with_interaction(symbol, state)
            .accessibility_label(label)
            .on_click(move || pending.set(Some(action.clone())))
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
                *self.notice.borrow_mut() = "Bell in a terminal session".into();
                changed = true;
            }
        }

        #[cfg(target_os = "mochios")]
        {
            let mut consent = self.consent.borrow_mut();
            let previous = consent.presentation_state();
            consent.poll(
                self.selected(),
                self.focused.get() && self.panel.get() == Panel::None && !self.find.state.is_focused(),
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
                    self.workspace.borrow_mut().new_tab(index)?;
                    self.panel.set(Panel::None);
                }
                Action::Dropdown => {
                    self.open_menu.set(true);
                }
                Action::CloseTab | Action::CloseTabId(_) => {
                    let w = self.workspace.borrow();
                    let target = match action {
                        Action::CloseTabId(id) => Some(id),
                        _ => w.tabs.get(w.active).map(|t| t.id),
                    };
                    let running = w
                        .tabs
                        .iter()
                        .find(|t| Some(t.id) == target)
                        .and_then(|t| t.root.as_ref())
                        .is_some_and(|root| {
                            let mut sessions = vec![];
                            root.leaves(&mut sessions);
                            sessions.iter().any(|p| p.session.borrow().running())
                        });
                    let confirm = w.settings.borrow().confirm_close;
                    drop(w);
                    self.close_target.set(target);
                    if confirm && running {
                        self.panel.set(Panel::CloseTab);
                    } else {
                        if let Some(id) = target {
                            self.workspace.borrow_mut().close_tab_id(id);
                        }
                        self.panel.set(Panel::None);
                    }
                }
                Action::Confirm => {
                    match self.panel.get() {
                        Panel::Paste => {
                            if let Some((id, text)) = self.pending_paste.borrow_mut().take() {
                                let pane = self
                                    .workspace
                                    .borrow()
                                    .all()
                                    .into_iter()
                                    .find(|p| p.id == id)
                                    .ok_or("The target session was closed")?;
                                if !pane.session.borrow_mut().paste(&text) {
                                    return Err("Paste was not accepted by the session".into());
                                }
                            }
                        }
                        Panel::CloseTab => {
                            if let Some(id) = self.close_target.take() {
                                self.workspace.borrow_mut().close_tab_id(id);
                            }
                        }
                        Panel::CloseWindow => {
                            self.exit_confirmed.set(true);
                            request_quit();
                        }
                        _ => {}
                    }
                    self.panel.set(Panel::None);
                }
                Action::Cancel => {
                    self.close_target.set(None);
                    self.pending_paste.borrow_mut().take();
                    self.panel.set(Panel::None);
                    self.editor.borrow_mut().take();
                    self.palette_query.state.set_focused(false);
                }
                Action::NextTab(direction) => {
                    let mut w = self.workspace.borrow_mut();
                    if !w.tabs.is_empty() {
                        w.active = (w.active as isize + direction as isize)
                            .rem_euclid(w.tabs.len() as isize)
                            as usize;
                        w.zoomed = false;
                    }
                }
                Action::MoveTab(direction) => {
                    let mut w = self.workspace.borrow_mut();
                    let other = w.active as isize + direction as isize;
                    if other >= 0 && (other as usize) < w.tabs.len() {
                        let active = w.active;
                        w.tabs.swap(active, other as usize);
                        w.active = other as usize;
                    }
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
                            "Match found in scrollback".into()
                        } else {
                            "No matching text".into()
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
                        .ok_or("No text is available in the session clipboard.")?;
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
                    *self.workspace.borrow().settings.borrow_mut() = settings;
                    self.editor.borrow_mut().take();
                    self.panel.set(Panel::None);
                    *self.notice.borrow_mut() =
                        "Settings saved. Profiles and scrollback limits apply to new sessions."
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
                Action::Rename => {
                    if let Some(tab) = self
                        .workspace
                        .borrow()
                        .tabs
                        .get(self.workspace.borrow().active)
                    {
                        self.rename
                            .state
                            .set_value(tab.name.clone().unwrap_or_default());
                        self.rename.state.set_focused(true);
                        self.panel.set(Panel::Rename);
                    }
                }
                Action::RenameApply => {
                    let name = self.rename.state.value();
                    if name.len() > 80 || name.chars().any(char::is_control) {
                        return Err(
                            "Use a tab name of up to 80 bytes without control characters.".into(),
                        );
                    }
                    let mut w = self.workspace.borrow_mut();
                    let index = w.active;
                    if let Some(tab) = w.tabs.get_mut(index) {
                        tab.name = if name.trim().is_empty() {
                            None
                        } else {
                            Some(name)
                        };
                    }
                    self.panel.set(Panel::None);
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            *self.notice.borrow_mut() = error;
        }
        let w = self.workspace.borrow();
        self.tab_selected
            .set(w.tabs.get(w.active).map(|t| t.id as usize).unwrap_or(0));
    }
    fn prepare_paste(&self, text: String) -> Result<(), String> {
        self.panel.set(Panel::None);
        if let Some(p) = self.selected() {
            if text.len() > 60_000 {
                return Err(
                    "Paste is limited to 60,000 bytes. Use a file for larger input.".into(),
                );
            }
            if text.contains(['\n', '\r']) {
                self.pending_paste.replace(Some((p.id, text)));
                self.panel.set(Panel::Paste);
            } else if !p.session.borrow_mut().paste(&text) {
                return Err("Paste was not accepted by the session.".into());
            }
        }
        Ok(())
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
                (label.to_lowercase().contains(&query) || entry.english.to_lowercase().contains(&query))
                    .then(|| (entry.action, label.to_owned(), entry.shortcut.to_owned()))
            })
            .collect()
    }

    fn command_entries(&self) -> Vec<PaletteEntry> {
        let default_profile = self.workspace.borrow().settings.borrow().default_profile;
        let mut commands: Vec<_> = [
            (Action::New(default_profile), "New tab", "新しいタブ", "Ctrl+Shift+T"),
            (Action::CloseTab, "Close tab", "タブを閉じる", "Ctrl+Shift+W"),
            (Action::NextTab(1), "Next tab", "次のタブ", "Ctrl+Tab"),
            (Action::NextTab(-1), "Previous tab", "前のタブ", "Ctrl+Shift+Tab"),
            (Action::Find, "Find in scrollback", "履歴を検索", "Ctrl+Shift+F"),
            (Action::Copy, "Copy selection", "選択範囲をコピー", "Ctrl+Shift+C"),
            (Action::Paste, "Paste", "貼り付け", "Ctrl+Shift+V"),
            (Action::SelectAll, "Select visible output", "表示中の出力を選択", "Ctrl+Shift+A"),
            (Action::Clear, "Clear screen and scrollback", "画面と履歴を消去", "Ctrl+Shift+K"),
            (Action::Zoom(1), "Increase text size", "文字を大きくする", "Ctrl++"),
            (Action::Zoom(-1), "Decrease text size", "文字を小さくする", "Ctrl+-"),
            (Action::Zoom(0), "Reset text size", "文字サイズを元に戻す", "Ctrl+0"),
            (Action::Rename, "Rename tab", "タブ名を変更", ""),
            (Action::Settings, "Settings and profiles", "設定とプロファイル", "Ctrl+,"),
        ].into_iter().map(|(action, english, japanese, shortcut)| PaletteEntry {
            action, english: english.into(), japanese: japanese.into(), shortcut,
        }).collect();
        for (index, profile) in self.workspace.borrow().settings.borrow().profiles.iter().enumerate() {
            commands.push(PaletteEntry {
                action: Action::New(index),
                english: format!("New tab: {}", profile.name).into(),
                japanese: format!("新しいタブ：{}", profile.name).into(),
                shortcut: "",
            });
        }
        commands
    }

    /// Uses standard ViewKit tabs and actions beside protected system controls.
    pub(crate) fn titlebar(self: &Rc<Self>) -> TitleBar {
        TitleBar::new()
            .height(Theme::current().layout.top_bar_height)
            .background(RectangleColor::SubtleSurface)
            .separator(true)
            .center(drag_region(TerminalTitleBar { core: self.clone() }).including_controls())
    }
    fn set_caption_keyboard(&self, focused: bool) {
        if self.caption_keyboard.replace(focused) != focused
            && let Some(pane) = self.selected()
        {
            pane.view.focused.set(
                !focused && self.panel.get() == Panel::None && !self.find.state.is_focused(),
            );
        }
    }

    fn select_caption_tab(&self) {
        let selected = self.tab_selected.get();
        let mut workspace = self.workspace.borrow_mut();
        if let Some(index) = workspace
            .tabs
            .iter()
            .position(|tab| tab.id as usize == selected)
        {
            if workspace.active != index {
                workspace.active = index;
                workspace.zoomed = false;
            }
        }
    }
    fn present_dropdown(&self, event: &ViewEvent, c: &mut EventContext<'_>) {
        if self.open_menu.replace(false) {
            if let Some(bounds) = self.caption_bounds.get() {
                let position = event.position().unwrap_or(Point::new(
                    bounds.origin.x + bounds.size.width,
                    bounds.origin.y,
                ));
                self.show_dropdown(
                    Point::new(
                        position
                            .x
                            .clamp(bounds.origin.x, bounds.origin.x + bounds.size.width),
                        bounds.origin.y + bounds.size.height,
                    ),
                    c,
                );
            }
        }
    }
    fn tabstrip(&self) -> HStack {
        let w = self.workspace.borrow();
        let width = Theme::current().layout.navigation_sidebar_width;
        let mut tabs = Tabs::with_interaction(self.tab_selected.binding(), self.tabs.clone())
            .item_width(width)
            .document_style()
            .enabled(self.panel.get() == Panel::None)
            .accessibility_label(self.language.text("Terminal tabs", "ターミナルのタブ"));
        for tab in &w.tabs {
            let title = tab.name.clone().unwrap_or_else(|| {
                let mut leaves = vec![];
                if let Some(root) = &tab.root {
                    root.leaves(&mut leaves);
                }
                leaves
                    .iter()
                    .find(|p| p.id == tab.active)
                    .map(|p| p.session.borrow().title())
                    .unwrap_or_else(|| self.display_title().into())
            });
            let pending = self.pending.clone();
            let id = tab.id;
            tabs = tabs.closable_item(tab.id as usize, title, move || {
                pending.set(Some(Action::CloseTabId(id)))
            });
        }
        let default = w.settings.borrow().default_profile;
        HStack::new()
            .alignment(StackAlignment::Center)
            .gap(StackGap::ExtraSmall)
            .child(
                CaptionTabs {
                    scroll: Scroll::new(self.tab_scroll.clone())
                        .axis(ScrollAxis::Horizontal)
                        .content(tabs),
                    state: self.tab_scroll.clone(),
                    reveal: self.tab_reveal.clone(),
                    tabs: self.tabs.clone(),
                    keyboard_in_caption: self.caption_keyboard.get(),
                    selected: self.tabs.ordered_values().iter()
                        .position(|value| *value == self.tab_selected.get()).unwrap_or(w.active),
                    count: w.tabs.len(),
                    item_width: width,
                }
                .layout()
                .height(Theme::current().tabs.height)
                .width(width * w.tabs.len() as f32)
                .flex_shrink(1.0),
            )
            .child(
                self.icon(
                    SymbolName::Plus,
                    self.language.text("New tab (Ctrl+Shift+T)", "新しいタブ（Ctrl+Shift+T）"),
                    Action::New(default),
                )
                .enabled(self.panel.get() == Panel::None)
                .layout()
                .flex_shrink(0.0),
            )
            .child(
                self.icon(
                    SymbolName::ChevronDown,
                    self.language.text("Profiles and terminal actions", "プロファイルとターミナルの操作"),
                    Action::Dropdown,
                )
                .enabled(self.panel.get() == Panel::None)
                .layout()
                .flex_shrink(0.0),
            )
            .child(Spacer::new())
    }
    fn show_dropdown(&self, position: Point, c: &mut EventContext<'_>) {
        let w = self.workspace.borrow();
        let mut actions = vec![];
        let mut items = vec![];
        for (index, profile) in w.settings.borrow().profiles.iter().enumerate() {
            actions.push(Action::New(index));
            items.push(ContextMenuItem {
                command_id: actions.len() as u32,
                label: match self.language {
                    Language::English => format!("New {} tab", profile.name),
                    Language::Japanese => format!("新しいタブ：{}", profile.name),
                },
                enabled: true,
                checked: false,
                destructive: false,
                separator: false,
            });
        }
        items.push(ContextMenuItem {
            command_id: 0,
            label: String::new(),
            enabled: false,
            checked: false,
            destructive: false,
            separator: true,
        });
        for (action, label) in [
            (Action::Find, self.language.text("Find…", "検索…")),
            (Action::Commands, self.language.text("Command palette…", "コマンドパレット…")),
            (Action::Settings, self.language.text("Settings…", "設定…")),
            (Action::CloseTab, self.language.text("Close tab", "タブを閉じる")),
        ] {
            let enabled =
                !w.tabs.is_empty() || matches!(action, Action::Commands | Action::Settings);
            let destructive = matches!(action, Action::CloseTab);
            actions.push(action);
            items.push(ContextMenuItem {
                command_id: actions.len() as u32,
                label: label.into(),
                enabled,
                checked: false,
                destructive,
                separator: false,
            });
        }
        let id = self.next_context.get() + 1;
        self.next_context.set(id);
        let (tab, pane) = w
            .tabs
            .get(w.active)
            .map(|t| (t.id, t.active))
            .unwrap_or((0, 0));
        self.context.replace(Some((id, tab, pane, actions)));
        c.show_context_menu(ContextMenuRequest {
            request_id: id,
            position,
            items,
        });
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
                    .child(self.button(self.language.text("Previous", "前へ"), Action::Search(true)))
                    .child(self.button(self.language.text("Next", "次へ"), Action::Search(false)))
                    .child(Spacer::new())
                    .child(self.button(self.language.text("Close Find", "検索を閉じる"), Action::Find)),
            )
    }
    fn settings_page(&self) -> Box<dyn View> {
        let slot = self.editor.borrow();
        let Some(e) = slot.as_ref() else {
            return Box::new(Text::body(self.language.text("Settings are not available.", "設定を開けません。")));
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
                .description(self.language.text("Leave empty to inherit.", "空欄にすると現在のディレクトリを引き継ぎます。"))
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
                    .child(self.button(self.language.text("Add Profile", "プロファイルを追加"), Action::AddProfile))
                    .child(self.button(self.language.text("Set as Default", "既定にする"), Action::DefaultProfile))
                    .child(
                        self.button(self.language.text("Remove Profile", "プロファイルを削除"), Action::RemoveProfile)
                            .enabled(e.draft.borrow().profiles.len() > 1),
                    ),
            )
            .child(Text::caption(format!(
                "{}{}",
                self.language.text("Default profile: ", "既定のプロファイル："),
                e.draft.borrow().profiles[e.draft.borrow().default_profile].name
            )));
        Box::new(
            VStack::new()
                .alignment(StackAlignment::Stretch)
                .gap(StackGap::None)
                .child(Toolbar::new(
                    ActionToolbar::new(self.toolbar.clone())
                        .title(self.language.text("Settings", "設定"))
                        .leading(Action::Cancel, self.button(self.language.text("Cancel", "キャンセル"), Action::Cancel))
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
                .child(Text::styled(self.language.text("Commands", "コマンド"), TextRole::TitleSmall))
                .child(Text::caption(if empty {
                    self.language.text("No commands match your search.", "一致するコマンドはありません。")
                } else {
                    self.language.text("↑↓ choose · Enter run · Esc close", "↑↓ 選択 · Enter 実行 · Esc 閉じる")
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
        } else if panel == Panel::Rename {
            content = content
                .child(Text::styled(self.language.text("Rename Tab", "タブ名を変更"), TextRole::TitleSmall))
                .child(self.rename.view.clone())
                .child(
                    HStack::new()
                        .gap(StackGap::Small)
                        .child(self.button(self.language.text("Cancel", "キャンセル"), Action::Cancel))
                        .child(self.button(self.language.text("Rename", "変更"), Action::RenameApply)),
                );
        } else {
            content=content.child(Text::styled(if panel==Panel::CloseWindow {self.language.text("Close Terminal?", "ターミナルを閉じますか？")} else {self.language.text("Close this tab?", "このタブを閉じますか？")},TextRole::TitleSmall)).child(Text::body(if panel==Panel::CloseWindow {self.language.text("All running sessions will be terminated. Terminal output is not restored after closing.", "実行中のセッションはすべて終了します。閉じた後に出力を復元することはできません。")} else {self.language.text("The process running in this tab will be terminated. Terminal output is not restored after closing.", "このタブで実行中の処理が終了します。閉じた後に出力を復元することはできません。")}))
            .child(HStack::new().gap(StackGap::Small).child(self.button(self.language.text("Cancel", "キャンセル"),Action::Cancel)).child(self.button(self.language.text("Close", "閉じる"),Action::Confirm).style(ButtonStyle::Danger)));
        }
        Dialog::new()
            .accessibility_label(if panel == Panel::Commands {
                self.language.text("Terminal commands", "ターミナルのコマンド")
            } else {
                self.language.text("Terminal confirmation", "ターミナルの確認")
            })
            .content(content)
    }
}
struct CaptionTabs {
    scroll: Scroll,
    state: ScrollState,
    reveal: Rc<Cell<Option<(usize, usize, u32)>>>,
    tabs: TabsInteractionState,
    keyboard_in_caption: bool,
    selected: usize,
    count: usize,
    item_width: f32,
}
impl CaptionTabs {
    fn reveal_index(&self, index: usize, bounds: Rect) -> bool {
        if bounds.size.width <= 0.0 {
            return false;
        }
        let right = (index + 1) as f32 * self.item_width;
        let minimum = (right - bounds.size.width).max(0.0);
        let maximum = (right - self.item_width).max(minimum);
        let offset = self.state.offset_x();
        let desired = offset.clamp(minimum, maximum);
        if desired == offset {
            return false;
        }
        self.state.set_offset(desired, 0.0);
        true
    }
}
impl View for CaptionTabs {
    fn measure(&self, constraints: Constraints, context: &mut MeasureContext<'_>) -> Size {
        self.scroll.measure(constraints, context)
    }
    fn paint(&self, bounds: Rect, context: &mut PaintContext<'_>) {
        let key = (self.selected, self.count, bounds.size.width.to_bits());
        if self.reveal.get() != Some(key) {
            let focused = if self.keyboard_in_caption {
                self.tabs.focused_document_index()
            } else {
                None
            };
            self.reveal_index(focused.unwrap_or(self.selected), bounds);
            self.reveal.set(Some(key));
        }
        self.scroll.paint(bounds, context);
    }
    fn handle_event(
        &self,
        bounds: Rect,
        event: &ViewEvent,
        context: &mut EventContext<'_>,
    ) -> EventResult {
        let result = self.scroll.handle_event(bounds, event, context);
        if context.focus_visible()
            && matches!(event, ViewEvent::KeyboardFocusRequested { bounds: Some(_) })
            && let Some(index) = self.tabs.focused_document_index()
            && self.reveal_index(index, bounds)
        {
            context.request_redraw_in(bounds);
        }
        result
    }
}

/// The keyboard reaches caption controls through a separate focus area.
/// Shell input remains with TerminalUi while that area is inactive.
struct TerminalTitleBar {
    core: Rc<Core>,
}
impl View for TerminalTitleBar {
    fn measure(&self, constraints: Constraints, context: &mut MeasureContext<'_>) -> Size {
        constraints.constrain(Size::new(
            constraints.maximum.width,
            context.theme.layout.top_bar_height,
        ))
    }
    fn paint(&self, bounds: Rect, context: &mut PaintContext<'_>) {
        self.core.caption_bounds.set(Some(bounds));
        self.core.tabstrip().paint(bounds, context);
    }
    fn handle_event(
        &self,
        bounds: Rect,
        event: &ViewEvent,
        context: &mut EventContext<'_>,
    ) -> EventResult {
        #[cfg(target_os = "mochios")]
        if self.core.consent.borrow_mut().event(
            self.core.content_bounds.get().unwrap_or(bounds),
            event,
            context,
        ) {
            return EventResult::Consumed;
        }
        match event {
            ViewEvent::FocusVisibilityChanged { visible: false }
            | ViewEvent::FocusChanged { focused: false } => self.core.set_caption_keyboard(false),
            _ => {}
        }
        if self.core.panel.get() == Panel::None
            && let ViewEvent::KeyPressed { key, modifiers } = event
        {
            let switch_area = *key == Key::Function(6)
                && modifiers.shortcut() && !modifiers.alt() && !modifiers.shift();
            let in_caption = self.core.caption_keyboard.get();
            if in_caption && (switch_area || (*key == Key::Escape && modifiers.bits() == 0)) {
                self.core.set_caption_keyboard(false);
                context.clear_keyboard_focus();
                context.request_redraw();
                return EventResult::Consumed;
            }
            if switch_area && self.core.tabs.request_item_focus(self.core.tab_selected.get(), context) {
                self.core.find.state.set_focused(false);
                return EventResult::Consumed;
            }
        }
        if !self.core.caption_keyboard.get() && matches!(
            event,
            ViewEvent::KeyPressed { .. }
                | ViewEvent::TextInput { .. }
                | ViewEvent::Backspace
                | ViewEvent::KeyReleased { .. }
        ) {
            return EventResult::Ignored;
        }
        let result = if self.core.panel.get() == Panel::None {
            self.core.tabstrip().handle_event(bounds, event, context)
        } else if event.requires_broadcast() {
            // Lifecycle cleanup must still reach controls hidden behind a dialog.
            self.core.tabstrip().handle_event(bounds, event, context);
            EventResult::Ignored
        } else {
            EventResult::Ignored
        };
        if let ViewEvent::KeyboardFocusRequested { bounds: target } = event {
            let in_caption = self.core.tabs.focused_document_index().is_some()
                || target.is_some_and(|target| {
                    bounds.contains(Point::new(
                        target.origin.x + target.size.width * 0.5,
                        target.origin.y + target.size.height * 0.5,
                    ))
                });
            self.core.set_caption_keyboard(context.focus_visible() && in_caption);
        }
        self.core.select_caption_tab();
        self.core.apply();
        self.core.present_dropdown(event, context);
        if result.is_consumed() {
            context.request_redraw();
        }
        result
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
            (b.size.height - ui_size::PANEL_VERTICAL_INSET * 2.0).clamp(0.0, ui_size::PANEL_MAX_HEIGHT)
        } else {
            let height = if matches!(self.core.panel.get(), Panel::CloseTab | Panel::CloseWindow) {
                let theme = Theme::current();
                theme.dialog.padding * 2.0 + theme.spacing.medium * 2.0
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
                Key::Tab => return Some(Action::NextTab(if m.shift() { -1 } else { 1 })),
                Key::PageUp if m.shift() => return Some(Action::MoveTab(-1)),
                Key::PageDown if m.shift() => return Some(Action::MoveTab(1)),
                Key::Character(c) => {
                    let c = c.to_ascii_lowercase();
                    return match (c, m.shift(), m.alt()) {
                        ('t', true, _) => Some(Action::New(
                            self.core
                                .workspace
                                .borrow()
                                .settings
                                .borrow()
                                .default_profile,
                        )),
                        ('w', true, _) => Some(Action::CloseTab),
                        ('w', _, true) => Some(Action::CloseTab),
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
        self.core.content_bounds.set(Some(b));
        self.core.apply();
        self.core.poll();
        for pane in self.core.workspace.borrow().all() {
            if pane.session.borrow_mut().buffer.take_title_changed()
                && let Some(caption) = self.core.caption_bounds.get()
            {
                c.request_redraw_in_at(caption, Instant::now());
            }
        }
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
        let active = w.tabs.get(w.active).map(|tab| tab.active);
        let pane_frames = w.frames(frames.body, c.theme.spacing.extra_small);
        let split = pane_frames.len() > 1;
        if pane_frames.is_empty() {
            ContentArea::pane(
                VStack::new()
                    .gap(StackGap::Medium)
                    .child(Text::styled(self.core.language.text("No open sessions", "開いているセッションはありません"), TextRole::TitleSmall))
                    .child(Text::body(self.core.language.text("Open a new tab to start a shell.", "新しいタブでシェルを開けます。")))
                    .child(
                        self.core
                            .button(self.core.language.text("New Tab", "新しいタブ"), Action::New(w.settings.borrow().default_profile)),
                    ),
            )
            .paint(frames.body, c);
        }
        for (pane, frame) in pane_frames {
            pane.view.focused.set(
                active == Some(pane.id)
                    && self.core.panel.get() == Panel::None
                    && !self.core.caption_keyboard.get()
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
                    pane.session.borrow().title()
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
            "Ctrl+Shift+T: new tab · Ctrl+Shift+P: commands".into()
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
                    let viewport = (self.modal_bounds(b).size.height - ui_size::PANEL_CHROME).max(row);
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
            if let Some((id, tab, pane, actions)) = self.core.context.borrow_mut().take() {
                let w = self.core.workspace.borrow();
                if id == *request_id
                    && ((tab == 0 && w.tabs.is_empty())
                        || w.tabs
                            .get(w.active)
                            .is_some_and(|t| t.id == tab && t.active == pane))
                {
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
                if let Some(root) = w.tabs.get(w.active).and_then(|t| t.root.as_ref()) {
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
                let active = w.active;
                if let Some(root) = w.tabs.get_mut(active).and_then(|t| t.root.as_mut()) {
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
                {
                    let mut w = self.core.workspace.borrow_mut();
                    let active = w.active;
                    w.tabs[active].active = pane.id;
                }
                self.core.find.state.set_focused(false);
                self.core.notice.borrow_mut().clear();
                if *button == PointerButton::Secondary && !pane.view.reports_mouse(c.modifiers()) {
                    let w = self.core.workspace.borrow();
                    let actions = vec![
                        Action::Copy,
                        Action::Paste,
                        Action::Find,
                        Action::Rename,
                        Action::CloseTab,
                    ];
                    let language = self.core.language;
                    let labels = [language.text("Copy", "コピー"), language.text("Paste", "貼り付け"),
                                  language.text("Find…", "検索…"), language.text("Rename Tab…", "タブ名を変更…"),
                                  language.text("Close Tab", "タブを閉じる")];
                    let id = self.core.next_context.get() + 1;
                    self.core.next_context.set(id);
                    self.core
                        .context
                        .replace(Some((id, w.tabs[w.active].id, pane.id, actions)));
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
                                destructive: i >= 4,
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
                .set(
                    active == Some(pane.id)
                        && !self.core.caption_keyboard.get()
                        && !self.core.find.state.is_focused(),
                );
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
        self.core.present_dropdown(e, c);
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
    struct TerminalWindow<'a>(&'a TerminalUi);
    fn window(ui: &TerminalUi) -> TerminalWindow<'_> {
        TerminalWindow(ui)
    }
    impl TerminalWindow<'_> {
        fn frames(&self, b: Rect, theme: &Theme) -> (Rect, Rect) {
            let layout = appcore::window::DecorationLayout {
                height: theme
                    .layout
                    .top_bar_height
                    .max(viewkit::decoration::metrics::TITLE_BAR_HEIGHT as f32)
                    .min(b.size.height),
                controls_width: viewkit::decoration::metrics::CONTROLS_WIDTH as f32,
                state: appcore::window::WindowState::Normal,
            };
            (
                layout.custom_bounds(b),
                Rect::new(
                    b.origin.x,
                    b.origin.y + layout.height,
                    b.size.width,
                    (b.size.height - layout.height).max(0.0),
                ),
            )
        }
    }
    impl View for TerminalWindow<'_> {
        fn paint(&self, bounds: Rect, context: &mut PaintContext<'_>) {
            let (caption, body) = self.frames(bounds, context.theme);
            self.0.paint(body, context);
            drag_region(TerminalTitleBar {
                core: self.0.core.clone(),
            })
            .including_controls()
            .paint(caption, context);
        }
        fn handle_event(
            &self,
            bounds: Rect,
            event: &ViewEvent,
            context: &mut EventContext<'_>,
        ) -> EventResult {
            let (caption, body) = self.frames(bounds, context.theme());
            let mut result = EventResult::Ignored;
            if event.requires_broadcast() || event.position().is_none_or(|p| caption.contains(p)) {
                result = drag_region(TerminalTitleBar {
                    core: self.0.core.clone(),
                })
                .including_controls()
                .handle_event(caption, event, context);
            }
            if result.is_consumed() && !event.requires_broadcast() {
                return result;
            }
            if event.requires_broadcast() || event.position().is_none_or(|p| body.contains(p)) {
                result = result.merge(self.0.handle_event(body, event, context));
            }
            result
        }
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

        core.workspace.borrow_mut().tabs.clear();
        assert!(!core.poll());
        assert!(core.next_poll.get().is_none());
    }

    #[test]
    fn japanese_command_search_keeps_english_aliases_and_shortcuts() {
        let v = fixture_in(Language::Japanese);
        for query in ["タブを閉じる", "close tab"] {
            v.core.palette_query.state.set_value(query);
            let commands = v.core.filtered_commands();
            assert_eq!(commands, [(Action::CloseTab, "タブを閉じる".into(), "Ctrl+Shift+W".into())]);
        }
        v.core.palette_query.state.set_value("新しいタブ");
        assert!(v.core.filtered_commands().iter().any(|(_, label, shortcut)|
            label == "新しいタブ" && shortcut == "Ctrl+Shift+T"
        ));
    }

    #[test]
    fn localized_setting_labels_keep_existing_palette_and_cursor_keys() {
        let mut saved = Settings::default();
        saved.palette = "Dark".into();
        saved.cursor = "Underline".into();
        let editor = Editor::new(saved, Language::Japanese);
        assert_eq!(editor.palette.display_value(&editor.palette.value.get()), "ダーク");
        assert_eq!(editor.cursor.display_value(&editor.cursor.value.get()), "下線");
        let updated = editor.settings().unwrap();
        assert_eq!(updated.palette, "Dark");
        assert_eq!(updated.cursor, "Underline");
    }

    #[test]
    fn integrated_caption_reserves_system_controls_and_removes_body_tabstrip() {
        let v = fixture();
        let options = WindowOptions::new("Terminal").titlebar(v.core.titlebar());
        assert_eq!(
            options.decoration(),
            appcore::window::DecorationMode::Integrated
        );
        assert!(options.validate().is_ok());
        for theme in [Theme::LIGHT, Theme::DARK] {
            for width in [360.0, 1040.0] {
                let bounds = Rect::new(0.0, 0.0, width, 700.0);
                let mut list = DisplayList::new();
                let mut nodes = Vec::new();
                let mut text = TextMeasurer::new();
                window(&v).paint(
                    bounds,
                    &mut PaintContext::new(&mut list, &theme, &theme.typography, &mut text)
                        .with_accessibility_nodes(&mut nodes),
                );
                let (caption, body) = window(&v).frames(bounds, &theme);
                for node in nodes.iter().filter(|n| {
                    n.role == AccessibilityRole::Tab
                        || n.label.as_deref() == Some("New tab (Ctrl+Shift+T)")
                        || n.label.as_deref() == Some("Profiles and terminal actions")
                }) {
                    assert!(node.bounds.origin.y >= caption.origin.y);
                    assert!(node.bounds.origin.y + node.bounds.size.height <= body.origin.y + 0.1);
                    assert!(
                        node.bounds.origin.x + node.bounds.size.width
                            <= caption.origin.x + caption.size.width + 0.1
                    );
                }
                nodes.clear();
                v.paint(
                    body,
                    &mut PaintContext::new(&mut list, &theme, &theme.typography, &mut text)
                        .with_accessibility_nodes(&mut nodes),
                );
                assert!(!nodes.iter().any(|n| n.role == AccessibilityRole::TabList));
                assert_eq!(
                    v.frames(
                        body,
                        &mut MeasureContext {
                            theme: &theme,
                            typography: &theme.typography,
                            text_measurer: &mut text
                        }
                    )
                    .body
                    .origin
                    .y,
                    body.origin.y
                );
            }
        }
    }
    #[test]
    fn new_tabs_remain_reachable_in_a_narrow_integrated_caption() {
        let v = fixture();
        for _ in 0..6 {
            v.core.queue(Action::New(0));
            v.core.apply();
        }
        for pane in v.core.workspace.borrow().all() {
            pane.session.borrow_mut().suppress_launch();
        }
        let theme = Theme::LIGHT;
        let mut list = DisplayList::new();
        let mut nodes = Vec::new();
        let mut text = TextMeasurer::new();
        window(&v).paint(
            Rect::new(0.0, 0.0, 360.0, 700.0),
            &mut PaintContext::new(&mut list, &theme, &theme.typography, &mut text)
                .with_accessibility_nodes(&mut nodes),
        );
        assert!(v.core.tab_scroll.offset_x() > 0.0);
        assert!(
            nodes
                .iter()
                .any(|node| node.role == AccessibilityRole::Tab && node.selected)
        );
        assert!(
            nodes
                .iter()
                .any(|node| node.label.as_deref() == Some("New tab (Ctrl+Shift+T)"))
        );
        assert!(
            nodes
                .iter()
                .any(|node| node.label.as_deref() == Some("Profiles and terminal actions"))
        );
    }

    #[test]
    fn keyboard_reveals_focused_document_tabs_in_a_narrow_caption() {
        use viewkit::{event::EventDispatcher, platform::PlatformEvent};

        for mut theme in [Theme::MATERIAL_LIGHT, Theme::MATERIAL_DARK] {
            theme.typography.label.size *= 24.0 / 13.0;
            theme.typography.label.line_height *= 24.0 / 13.0;
            let ui = fixture();
            for _ in 0..6 {
                ui.core.queue(Action::New(0));
                ui.core.apply();
            }
            ui.core.queue(Action::NextTab(1));
            ui.core.apply();
            for pane in ui.core.workspace.borrow().all() {
                pane.session.borrow_mut().suppress_launch();
            }

            let view = window(&ui);
            let bounds = Rect::new(0., 0., 500., 680.);
            let mut text = TextMeasurer::new();
            let mut dispatcher = EventDispatcher::new();
            let paint = |text: &mut TextMeasurer| {
                let mut list = DisplayList::new();
                let mut nodes = Vec::new();
                view.paint(bounds, &mut PaintContext::new(&mut list, &theme, &theme.typography, text)
                    .with_accessibility_nodes(&mut nodes));
                nodes
            };
            let dispatch = |dispatcher: &mut EventDispatcher, text: &mut TextMeasurer, event| {
                dispatcher.dispatch(&view, bounds, &event,
                    &mut EventContext::new(&theme, &theme.typography, text))
            };
            let redraw = |dispatcher: &mut EventDispatcher, text: &mut TextMeasurer| {
                dispatcher.set_accessibility_nodes(&paint(text));
                dispatch(dispatcher, text, PlatformEvent::RedrawRequested);
                paint(text)
            };
            let key = |key, bits| PlatformEvent::KeyPressed { key, modifiers: KeyModifiers::from_bits(bits) };
            let assert_visible = |nodes: &[viewkit::accessibility::AccessibilityNode], index| {
                let tab = nodes.iter().filter(|node| node.role == AccessibilityRole::Tab).nth(index).unwrap();
                let plus = nodes.iter().find(|node| node.label.as_deref() == Some("New tab (Ctrl+Shift+T)")).unwrap();
                assert!(tab.focused);
                assert!(tab.bounds.origin.x >= -1.0 && tab.bounds.origin.x + tab.bounds.size.width <= plus.bounds.origin.x,
                    "keyboard focus must reveal the entire tab inside the scroll viewport");
            };

            dispatcher.set_accessibility_nodes(&paint(&mut text));
            dispatch(&mut dispatcher, &mut text, PlatformEvent::Focused(true));
            dispatch(&mut dispatcher, &mut text, key(Key::Function(6), KeyModifiers::CONTROL));
            assert_visible(&redraw(&mut dispatcher, &mut text), 0);
            assert_eq!(ui.core.tab_scroll.offset_x(), 0.0);

            dispatch(&mut dispatcher, &mut text, key(Key::Tab, 0));
            assert!(ui.core.tab_scroll.offset_x() > 0.0,
                "Tab must reveal an offscreen target before switching shell sessions");
            assert!(ui.core.caption_keyboard.get());
            assert_visible(&redraw(&mut dispatcher, &mut text), 1);
            assert_eq!(ui.core.workspace.borrow().active, 0);
            assert!(!ui.core.selected().unwrap().view.focused.get());

            dispatch(&mut dispatcher, &mut text, key(Key::End, 0));
            assert!(ui.core.caption_keyboard.get());
            assert_visible(&redraw(&mut dispatcher, &mut text), 6);
            assert_eq!(ui.core.workspace.borrow().active, 6);
            dispatch(&mut dispatcher, &mut text, key(Key::Home, 0));
            assert_visible(&redraw(&mut dispatcher, &mut text), 0);
            assert_eq!(ui.core.workspace.borrow().active, 0);
            dispatch(&mut dispatcher, &mut text, key(Key::Escape, 0));
            assert!(ui.core.selected().unwrap().view.focused.get());
        }
    }

    #[test]
    fn caption_does_not_consume_terminal_keys_or_text_input() {
        let v = fixture();
        let theme = Theme::LIGHT;
        let mut text = TextMeasurer::new();
        let mut cx = EventContext::new(&theme, &theme.typography, &mut text);
        let view = TerminalTitleBar {
            core: v.core.clone(),
        };
        let bounds = Rect::new(0.0, 0.0, 900.0, theme.layout.top_bar_height);
        for event in [
            ViewEvent::KeyPressed {
                key: Key::Enter,
                modifiers: KeyModifiers::default(),
            },
            ViewEvent::KeyPressed {
                key: Key::ArrowLeft,
                modifiers: KeyModifiers::default(),
            },
            ViewEvent::TextInput { text: "ls".into() },
            ViewEvent::Backspace,
        ] {
            assert!(!view.handle_event(bounds, &event, &mut cx).is_consumed());
            assert!(cx.take_context_menu_request().is_none());
        }
        assert_eq!(v.core.workspace.borrow().tabs.len(), 1);
    }

    #[test]
    fn workspace_commands_settings_cancel_and_close_confirmation_are_functional() {
        let v = fixture();
        let c = &v.core;
        c.queue(Action::New(0));
        c.apply();
        assert_eq!(c.workspace.borrow().all().len(), 2);
        for p in c.workspace.borrow().all() {
            p.session.borrow_mut().suppress_launch();
        }
        c.queue(Action::CloseTab);
        c.apply();
        assert!(c.panel.get() == Panel::CloseTab);
        c.queue(Action::Cancel);
        c.apply();
        assert_eq!(c.workspace.borrow().all().len(), 2);
        c.queue(Action::CloseTab);
        c.apply();
        c.queue(Action::Confirm);
        c.apply();
        assert_eq!(c.workspace.borrow().all().len(), 1);
        c.queue(Action::New(0));
        c.apply();
        assert_eq!(c.workspace.borrow().tabs.len(), 2);
        c.queue(Action::NextTab(-1));
        c.apply();
        assert_eq!(c.workspace.borrow().active, 0);
        c.queue(Action::Settings);
        c.apply();
        c.editor
            .borrow()
            .as_ref()
            .unwrap()
            .name
            .state
            .set_value("Changed");
        c.queue(Action::Cancel);
        c.apply();
        assert_eq!(
            c.workspace.borrow().settings.borrow().profiles[0].name,
            "Shell"
        );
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
        window(&v).handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::ArrowRight,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert_eq!(v.core.workspace.borrow().tabs.len(), 1);
        window(&v).handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::Character('f'),
                modifiers: KeyModifiers::from_bits(KeyModifiers::CONTROL | KeyModifiers::SHIFT),
            },
            &mut cx,
        );
        assert!(v.core.find_visible.get());
        window(&v).handle_event(
            b,
            &ViewEvent::TextInput {
                text: "search".into(),
            },
            &mut cx,
        );
        assert_eq!(v.core.find.state.value(), "search");
        window(&v).handle_event(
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
    fn keyboard_can_enter_the_tab_strip_activate_a_tab_and_return_to_the_shell() {
        use viewkit::{
            accessibility::AccessibilityRole,
            event::EventDispatcher,
            platform::PlatformEvent,
        };

        for theme in [Theme::MATERIAL_LIGHT, Theme::MATERIAL_DARK] {
            let ui = fixture();
            ui.core.queue(Action::New(0));
            ui.core.apply();
            ui.core.queue(Action::NextTab(-1));
            ui.core.apply();
            for pane in ui.core.workspace.borrow().all() {
                pane.session.borrow_mut().suppress_launch();
            }

            let view = window(&ui);
            let bounds = Rect::new(0., 0., 1040., 700.);
            let mut dispatcher = EventDispatcher::new();
            let mut text = TextMeasurer::new();
            let paint = |text: &mut TextMeasurer| {
                let mut display = DisplayList::new();
                let mut nodes = Vec::new();
                view.paint(bounds, &mut PaintContext::new(&mut display, &theme, &theme.typography, text)
                    .with_accessibility_nodes(&mut nodes));
                nodes
            };
            let dispatch = |dispatcher: &mut EventDispatcher, text: &mut TextMeasurer, event| {
                dispatcher.dispatch(&view, bounds, &event,
                    &mut EventContext::new(&theme, &theme.typography, text))
            };
            let key = |key, bits| PlatformEvent::KeyPressed { key, modifiers: KeyModifiers::from_bits(bits) };
            let focused_tab = |nodes: &[viewkit::accessibility::AccessibilityNode]| {
                nodes.iter().filter(|node| node.role == AccessibilityRole::Tab).position(|node| node.focused)
            };

            dispatcher.set_accessibility_nodes(&paint(&mut text));
            dispatch(&mut dispatcher, &mut text, PlatformEvent::Focused(true));
            dispatch(&mut dispatcher, &mut text, key(Key::Function(6), KeyModifiers::CONTROL));
            dispatcher.set_accessibility_nodes(&paint(&mut text));
            dispatch(&mut dispatcher, &mut text, PlatformEvent::RedrawRequested);
            assert_eq!(focused_tab(&paint(&mut text)), Some(0), "Ctrl+F6 must focus the selected tab");
            assert!(!ui.core.selected().unwrap().view.focused.get());
            dispatch(&mut dispatcher, &mut text, PlatformEvent::KeyReleased {
                key: Key::Function(6),
                modifiers: KeyModifiers::from_bits(KeyModifiers::CONTROL),
            });
            assert!(!ui.core.selected().unwrap().view.focused.get(),
                "releasing the caption shortcut must keep the shell unfocused");

            dispatch(&mut dispatcher, &mut text, key(Key::Tab, 0));
            assert_eq!(focused_tab(&paint(&mut text)), Some(1));
            assert_eq!(ui.core.workspace.borrow().active, 0, "navigation must not switch shell sessions");
            dispatch(&mut dispatcher, &mut text, key(Key::Enter, 0));
            assert_eq!(ui.core.workspace.borrow().active, 1);
            dispatch(&mut dispatcher, &mut text, key(Key::ArrowLeft, 0));
            assert_eq!(focused_tab(&paint(&mut text)), Some(0));
            assert_eq!(ui.core.workspace.borrow().active, 0);
            dispatch(&mut dispatcher, &mut text, key(Key::Escape, 0));
            assert_eq!(focused_tab(&paint(&mut text)), None);
            assert!(ui.core.selected().unwrap().view.focused.get());
        }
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
        v.core.palette_query.state.set_value("New tab");
        window(&v).handle_event(
            b,
            &ViewEvent::KeyPressed {
                key: Key::ArrowDown,
                modifiers: KeyModifiers::default(),
            },
            &mut cx,
        );
        assert_eq!(v.core.palette_index.get(), 1);
        window(&v).handle_event(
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
    fn compact_bar_adds_tabs_and_opens_the_actual_action_menu() {
        let v = fixture();
        let b = Rect::new(0., 0., 1040., 700.);
        let t = Theme::LIGHT;
        let mut list = DisplayList::new();
        let mut text = TextMeasurer::new();
        let mut nodes = vec![];
        window(&v).paint(
            b,
            &mut PaintContext::new(&mut list, &t, &t.typography, &mut text)
                .with_accessibility_nodes(&mut nodes),
        );
        assert!(
            !nodes
                .iter()
                .any(|n| n.label.as_deref() == Some("Split Right"))
        );
        let plus = nodes
            .iter()
            .find(|n| n.label.as_deref() == Some("New tab (Ctrl+Shift+T)"))
            .unwrap()
            .bounds;
        let mut event_text = TextMeasurer::new();
        let mut cx = EventContext::new(&t, &t.typography, &mut event_text);
        let click = |v: &TerminalUi, bounds: Rect, cx: &mut EventContext<'_>| {
            let p = Point::new(
                bounds.origin.x + bounds.size.width / 2.,
                bounds.origin.y + bounds.size.height / 2.,
            );
            for e in [
                ViewEvent::PointerPressed {
                    position: p,
                    button: PointerButton::Primary,
                },
                ViewEvent::PointerReleased {
                    position: p,
                    button: PointerButton::Primary,
                },
            ] {
                window(&v).handle_event(b, &e, cx);
            }
        };
        click(&v, plus, &mut cx);
        assert_eq!(v.core.workspace.borrow().tabs.len(), 2);
        for p in v.core.workspace.borrow().all() {
            p.session.borrow_mut().suppress_launch();
        }
        nodes.clear();
        window(&v).paint(
            b,
            &mut PaintContext::new(&mut list, &t, &t.typography, &mut text)
                .with_accessibility_nodes(&mut nodes),
        );
        let menu = nodes
            .iter()
            .find(|n| n.label.as_deref() == Some("Profiles and terminal actions"))
            .unwrap()
            .bounds;
        click(&v, menu, &mut cx);
        let request = cx
            .take_context_menu_request()
            .expect("chevron must open a real menu");
        let settings = request
            .items
            .iter()
            .find(|item| item.label == "Settings…")
            .unwrap()
            .command_id;
        window(&v).handle_event(
            b,
            &ViewEvent::ContextMenuResult {
                request_id: request.request_id,
                command_id: Some(settings),
            },
            &mut cx,
        );
        assert!(v.core.panel.get() == Panel::Settings);
    }
    #[test]
    fn closing_an_inactive_tab_does_not_switch_the_active_session() {
        let v = fixture();
        let first = v.core.selected().unwrap().id;
        v.core.queue(Action::New(0));
        v.core.apply();
        let second = v.core.selected().unwrap().id;
        v.core.queue(Action::NextTab(-1));
        v.core.apply();
        v.core
            .workspace
            .borrow()
            .settings
            .borrow_mut()
            .confirm_close = false;
        v.core.queue(Action::CloseTabId(second));
        v.core.apply();
        assert_eq!(v.core.selected().unwrap().id, first);
        assert_eq!(v.core.workspace.borrow().tabs.len(), 1);
    }
    #[test]
    fn split_and_pane_commands_are_absent_from_the_public_ui() {
        let v = fixture();
        assert!(
            !v.core
                .command_entries()
                .iter()
                .any(|entry| entry.english.to_lowercase().contains("split")
                    || entry.english.to_lowercase().contains("pane"))
        );
        assert!(
            v.key(
                Key::Character('d'),
                KeyModifiers::from_bits(KeyModifiers::CONTROL | KeyModifiers::SHIFT)
            )
            .is_none()
        );
        assert!(
            v.key(
                Key::Character('d'),
                KeyModifiers::from_bits(KeyModifiers::CONTROL | KeyModifiers::ALT)
            )
            .is_none()
        );
        let t = Theme::LIGHT;
        let mut text = TextMeasurer::new();
        let mut c = EventContext::new(&t, &t.typography, &mut text);
        v.core.show_dropdown(Point::new(200., 40.), &mut c);
        let menu = c.take_context_menu_request().unwrap();
        assert!(
            !menu
                .items
                .iter()
                .any(|i| i.label.to_lowercase().contains("split")
                    || i.label.to_lowercase().contains("pane"))
        );
    }
    #[test]
    fn native_views_paint_small_large_tabs_and_modal_without_borrow_panics() {
        let v = fixture();
        v.core.queue(Action::New(0));
        v.core.apply();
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
                    Panel::CloseTab,
                    Panel::Paste,
                    Panel::Rename,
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
                    window(&v).paint(
                        b,
                        &mut PaintContext::new(&mut list, &theme, &theme.typography, &mut text),
                    );
                }
            }
        }
    }
}
