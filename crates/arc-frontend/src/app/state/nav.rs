#[derive(Debug, Clone, PartialEq)]
pub struct FlatpakrefLink {
    pub title: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepoLink {
    pub title: String,
    pub url: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileLink {
    pub path: String,
    pub file_name: String,
    pub pkg_name: String,
    pub is_appimage: bool,
    pub is_bundle: bool,
    pub flatpak_alt: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Page {
    Home,
    Search,
    Installed,
    Downloads,
    Settings,
    List(String),
    Category(String),
    Detail(String),
    Story(String),
    Flatpakref(FlatpakrefLink),
    AddRepo(RepoLink),
    InstallFile(FileLink),
}

pub struct Nav {
    tab: Page,
    stack: Vec<Page>,
    forward: Vec<Page>,
}

impl Default for Nav {
    fn default() -> Self {
        Self {
            tab: Page::Home,
            stack: Vec::new(),
            forward: Vec::new(),
        }
    }
}

impl Nav {
    pub fn current(&self) -> &Page {
        self.stack.last().unwrap_or(&self.tab)
    }

    pub fn tab(&self) -> &Page {
        &self.tab
    }

    pub fn can_back(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn open_tab(&mut self, tab: Page) -> bool {
        if self.tab == tab && self.stack.is_empty() {
            return false;
        }
        self.tab = tab;
        self.stack.clear();
        self.forward.clear();
        true
    }

    pub fn push(&mut self, page: Page) -> bool {
        if *self.current() == page {
            return false;
        }
        if let Some(index) = self.stack.iter().position(|p| *p == page) {
            self.stack.truncate(index + 1);
        } else {
            self.stack.push(page);
            self.forward.clear();
        }
        true
    }

    pub fn back(&mut self) -> bool {
        let Some(page) = self.stack.pop() else {
            return false;
        };
        self.forward.push(page);
        true
    }

    pub fn forward(&mut self) -> bool {
        let Some(page) = self.forward.pop() else {
            return false;
        };
        self.stack.push(page);
        true
    }

    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        std::iter::once(&self.tab)
            .chain(self.stack.iter())
            .chain(self.forward.iter())
    }
}
