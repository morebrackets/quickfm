use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Event, Subscription, Task, Theme, event};
use quickfm_core::{
    DirectoryListing, FileEntry, NavigationHistory, Place, SortColumn, SortSpec, default_places,
    expand_user_path, list_directory, mounted_volumes, sort_entries,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub enum Message {
    NavigateTo(PathBuf),
    GoBack,
    GoForward,
    GoUp,
    GoHome,
    Refresh,
    LocationInputChanged(String),
    LocationSubmitted,
    FilterChanged(String),
    ClearFilter,
    ToggleHidden,
    ToggleTheme,
    SortBy(SortColumn),
    EntryClicked(PathBuf),
    OpenSelected,
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    DirectoryLoaded {
        tab_id: u64,
        request_id: u64,
        result: Result<DirectoryListing, String>,
    },
    OpenFileResult(Result<(), String>),
    KeyboardShortcut(Shortcut),
}

#[derive(Debug, Clone, Copy)]
pub enum Shortcut {
    Back,
    Forward,
    Up,
    Refresh,
    ToggleHidden,
    NewTab,
    CloseTab,
    Escape,
    OpenSelected,
}

#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub history: NavigationHistory,
    pub location_input: String,
    pub filter: String,
    pub entries: Vec<FileEntry>,
    pub hidden_count: usize,
    pub selected: Option<PathBuf>,
    pub loading: bool,
    pub error: Option<String>,
    pub request_id: u64,
}

impl Tab {
    fn new(id: u64, initial_path: PathBuf) -> Self {
        let location_input = initial_path.display().to_string();
        Self {
            id,
            history: NavigationHistory::new(initial_path),
            location_input,
            filter: String::new(),
            entries: Vec::new(),
            hidden_count: 0,
            selected: None,
            loading: true,
            error: None,
            request_id: 0,
        }
    }

    pub fn current_dir(&self) -> &std::path::Path {
        self.history.current()
    }

    pub fn title(&self) -> String {
        let current = self.current_dir();
        current
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| current.display().to_string())
    }

    pub fn visible_entries(&self) -> Vec<&FileEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.matches_filter(&self.filter))
            .collect()
    }
}

pub struct QuickFm {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub places: Vec<Place>,
    pub volumes: Vec<Place>,
    pub show_hidden: bool,
    pub sort: SortSpec,
    pub dark_mode: bool,
    pub status_notice: Option<String>,
    next_tab_id: u64,
    last_click: Option<(PathBuf, Instant)>,
}

impl QuickFm {
    pub fn boot() -> (Self, Task<Message>) {
        let initial_dir = initial_directory();
        let first_tab = Tab::new(1, initial_dir);

        let mut app = Self {
            tabs: vec![first_tab],
            active_tab: 0,
            places: default_places(),
            volumes: mounted_volumes(),
            show_hidden: false,
            sort: SortSpec::default(),
            dark_mode: true,
            status_notice: None,
            next_tab_id: 2,
            last_click: None,
        };

        let task = app.reload_tab(0);
        (app, task)
    }

    pub fn title(&self) -> String {
        let tab = self.active_tab();
        format!("{} — QuickFM", tab.title())
    }

    pub fn theme(&self) -> Theme {
        if self.dark_mode {
            Theme::Dark
        } else {
            Theme::Light
        }
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }

    fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }

    pub fn subscription(&self) -> Subscription<Message> {
        event::listen_with(|evt, status, _id| {
            let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = evt else {
                return None;
            };

            let shortcut = match (key.as_ref(), modifiers) {
                (Key::Named(Named::ArrowLeft), m) if m == Modifiers::ALT => Some(Shortcut::Back),
                (Key::Named(Named::ArrowRight), m) if m == Modifiers::ALT => {
                    Some(Shortcut::Forward)
                }
                (Key::Named(Named::ArrowUp), m) if m == Modifiers::ALT => Some(Shortcut::Up),
                (Key::Named(Named::F5), m) if m.is_empty() => Some(Shortcut::Refresh),
                (Key::Character("h"), m) if m.control() && !m.alt() => Some(Shortcut::ToggleHidden),
                (Key::Character("t"), m) if m.control() && !m.alt() => Some(Shortcut::NewTab),
                (Key::Character("w"), m) if m.control() && !m.alt() => Some(Shortcut::CloseTab),
                (Key::Named(Named::Escape), m) if m.is_empty() => Some(Shortcut::Escape),
                (Key::Named(Named::Enter), m)
                    if m.is_empty() && status == event::Status::Ignored =>
                {
                    Some(Shortcut::OpenSelected)
                }
                _ => None,
            };

            shortcut.map(Message::KeyboardShortcut)
        })
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::NavigateTo(path) => self.navigate_active(path),

            Message::GoBack => {
                let target = self.active_tab_mut().history.go_back().map(PathBuf::from);
                if let Some(path) = target {
                    self.sync_location_and_reload(self.active_tab, path)
                } else {
                    Task::none()
                }
            }

            Message::GoForward => {
                let target = self
                    .active_tab_mut()
                    .history
                    .go_forward()
                    .map(PathBuf::from);
                if let Some(path) = target {
                    self.sync_location_and_reload(self.active_tab, path)
                } else {
                    Task::none()
                }
            }

            Message::GoUp => {
                let parent = self.active_tab().current_dir().parent().map(PathBuf::from);
                if let Some(path) = parent {
                    self.navigate_active(path)
                } else {
                    Task::none()
                }
            }

            Message::GoHome => {
                let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
                self.navigate_active(home)
            }

            Message::Refresh => {
                self.volumes = mounted_volumes();
                self.reload_tab(self.active_tab)
            }

            Message::LocationInputChanged(value) => {
                self.active_tab_mut().location_input = value;
                Task::none()
            }

            Message::LocationSubmitted => {
                let raw = self.active_tab().location_input.clone();
                let target = expand_user_path(&raw);
                self.navigate_active(target)
            }

            Message::FilterChanged(value) => {
                self.active_tab_mut().filter = value;
                Task::none()
            }

            Message::ClearFilter => {
                let tab = self.active_tab_mut();
                tab.filter.clear();
                tab.selected = None;
                self.status_notice = None;
                Task::none()
            }

            Message::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.reload_all_tabs()
            }

            Message::ToggleTheme => {
                self.dark_mode = !self.dark_mode;
                Task::none()
            }

            Message::SortBy(column) => {
                self.sort.toggle_column(column);
                let sort = self.sort;
                for tab in &mut self.tabs {
                    sort_entries(&mut tab.entries, sort);
                }
                Task::none()
            }

            Message::EntryClicked(path) => {
                let now = Instant::now();
                let is_double_click = self.last_click.as_ref().is_some_and(|(prev, ts)| {
                    *prev == path && now.duration_since(*ts) <= DOUBLE_CLICK_WINDOW
                });

                self.active_tab_mut().selected = Some(path.clone());
                self.status_notice = None;

                if is_double_click {
                    self.last_click = None;
                    self.activate_path(path)
                } else {
                    self.last_click = Some((path, now));
                    Task::none()
                }
            }

            Message::OpenSelected => {
                if let Some(path) = self.active_tab().selected.clone() {
                    self.activate_path(path)
                } else {
                    Task::none()
                }
            }

            Message::NewTab => {
                let current = self.active_tab().current_dir().to_path_buf();
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(Tab::new(id, current));
                self.active_tab = self.tabs.len() - 1;
                self.reload_tab(self.active_tab)
            }

            Message::SelectTab(index) => {
                if index < self.tabs.len() {
                    self.active_tab = index;
                    self.status_notice = None;
                }
                Task::none()
            }

            Message::CloseTab(index) => {
                if self.tabs.len() <= 1 || index >= self.tabs.len() {
                    return Task::none();
                }
                self.tabs.remove(index);
                if self.active_tab >= self.tabs.len() {
                    self.active_tab = self.tabs.len() - 1;
                }
                Task::none()
            }

            Message::DirectoryLoaded {
                tab_id,
                request_id,
                result,
            } => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                    if tab.request_id != request_id {
                        return Task::none();
                    }
                    tab.loading = false;
                    match result {
                        Ok(mut listing) => {
                            sort_entries(&mut listing.entries, self.sort);
                            tab.entries = listing.entries;
                            tab.hidden_count = listing.hidden_count;
                            tab.error = None;
                            tab.selected = None;
                        }
                        Err(err) => {
                            tab.entries.clear();
                            tab.hidden_count = 0;
                            tab.error = Some(err);
                        }
                    }
                }
                Task::none()
            }

            Message::OpenFileResult(result) => {
                if let Err(err) = result {
                    self.status_notice = Some(format!("Could not open file: {err}"));
                }
                Task::none()
            }

            Message::KeyboardShortcut(shortcut) => match shortcut {
                Shortcut::Back => self.update(Message::GoBack),
                Shortcut::Forward => self.update(Message::GoForward),
                Shortcut::Up => self.update(Message::GoUp),
                Shortcut::Refresh => self.update(Message::Refresh),
                Shortcut::ToggleHidden => self.update(Message::ToggleHidden),
                Shortcut::NewTab => self.update(Message::NewTab),
                Shortcut::CloseTab => self.update(Message::CloseTab(self.active_tab)),
                Shortcut::Escape => self.update(Message::ClearFilter),
                Shortcut::OpenSelected => self.update(Message::OpenSelected),
            },
        }
    }

    fn activate_path(&mut self, path: PathBuf) -> Task<Message> {
        let is_dir = self
            .active_tab()
            .entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.is_directory())
            .unwrap_or_else(|| path.is_dir());

        if is_dir {
            self.navigate_active(path)
        } else {
            self.status_notice = Some(format!("Opening {}...", path.display()));
            Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || open::that(&path))
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())
                },
                Message::OpenFileResult,
            )
        }
    }

    fn navigate_active(&mut self, path: PathBuf) -> Task<Message> {
        self.status_notice = None;
        let idx = self.active_tab;
        self.tabs[idx].history.visit(path.clone());
        self.tabs[idx].filter.clear();
        self.sync_location_and_reload(idx, path)
    }

    fn sync_location_and_reload(&mut self, tab_index: usize, path: PathBuf) -> Task<Message> {
        self.tabs[tab_index].location_input = path.display().to_string();
        self.reload_tab(tab_index)
    }

    fn reload_tab(&mut self, tab_index: usize) -> Task<Message> {
        let show_hidden = self.show_hidden;
        let tab = &mut self.tabs[tab_index];
        tab.request_id += 1;
        tab.loading = true;
        tab.error = None;

        let tab_id = tab.id;
        let request_id = tab.request_id;
        let path = tab.current_dir().to_path_buf();

        Task::perform(
            async move {
                list_directory(path, show_hidden)
                    .await
                    .map_err(|err| err.to_string())
            },
            move |result| Message::DirectoryLoaded {
                tab_id,
                request_id,
                result,
            },
        )
    }

    fn reload_all_tabs(&mut self) -> Task<Message> {
        let tasks: Vec<Task<Message>> = (0..self.tabs.len()).map(|i| self.reload_tab(i)).collect();
        Task::batch(tasks)
    }
}

fn initial_directory() -> PathBuf {
    if let Some(arg) = std::env::args().nth(1) {
        let candidate = expand_user_path(&arg);
        if candidate.is_dir() {
            return candidate;
        }
    }

    dirs::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}
