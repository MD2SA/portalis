use super::*;
use portalis_core::config::Config;
use portalis_core::organisations::Organisation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormMode {
    Add,
    Rename,
}

impl FormMode {
    pub(super) fn title(self) -> &'static str {
        match self {
            FormMode::Add => "Add server",
            FormMode::Rename => "Rename server",
        }
    }

    pub(super) fn subtitle(self) -> &'static str {
        match self {
            FormMode::Add => "The new server becomes active.",
            FormMode::Rename => "Only the name changes. Its settings stay the same.",
        }
    }

    pub(super) fn submit_label(self) -> &'static str {
        match self {
            FormMode::Add => "Add server",
            FormMode::Rename => "Rename",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditorField {
    Name,
    Portal,
}

impl EditorField {
    pub(super) fn id(self) -> &'static str {
        match self {
            EditorField::Name => "server-editor-name",
            EditorField::Portal => "server-editor-portal",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            EditorField::Name => "Server name",
            EditorField::Portal => "Server address",
        }
    }

    pub(super) fn placeholder(self) -> &'static str {
        match self {
            EditorField::Name => "Server name",
            EditorField::Portal => "vpn.example.com (optional)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServerDraft {
    pub(super) mode: FormMode,
    pub(super) target: String,
    pub(super) name: String,
    pub(super) portal: String,
    pub(super) organisation: Option<Organisation>,
}

pub(super) struct ServerForm {
    pub(super) mode: FormMode,
    target: String,
    pub(super) name: TextField,
    pub(super) portal: TextField,
    pub(super) organisation_search: TextField,
    pub(super) organisation_scroll: gpui::ScrollHandle,
    pub(super) organisation_selected: usize,
    pub(super) organisations_open: bool,
    pub(super) organisation: Option<Organisation>,
    pub(super) error: Option<String>,
}

impl ServerForm {
    pub(super) fn add() -> Self {
        Self {
            mode: FormMode::Add,
            target: String::new(),
            name: TextField::new(String::new()),
            portal: TextField::new(String::new()),
            organisation_search: TextField::new(String::new()),
            organisation_scroll: gpui::ScrollHandle::new(),
            organisation_selected: 0,
            organisations_open: false,
            organisation: None,
            error: None,
        }
    }

    pub(super) fn rename(name: &str) -> Self {
        Self {
            mode: FormMode::Rename,
            target: name.to_string(),
            name: TextField::new(name.to_string()),
            portal: TextField::new(String::new()),
            organisation_search: TextField::new(String::new()),
            organisation_scroll: gpui::ScrollHandle::new(),
            organisation_selected: 0,
            organisations_open: false,
            organisation: None,
            error: None,
        }
    }

    pub(super) fn ensure_focus(&mut self, cx: &App) {
        self.name.ensure_focus(cx);
        self.portal.ensure_focus(cx);
        self.organisation_search.ensure_focus(cx);
    }

    pub(super) fn field(&self, field: EditorField) -> &TextField {
        match field {
            EditorField::Name => &self.name,
            EditorField::Portal => &self.portal,
        }
    }

    pub(super) fn field_mut(&mut self, field: EditorField) -> &mut TextField {
        match field {
            EditorField::Name => &mut self.name,
            EditorField::Portal => &mut self.portal,
        }
    }

    pub(super) fn pick_organisation(&mut self, organisation: &Organisation, config: &Config) {
        self.name
            .set(organisation_profile_name(config, organisation));
        self.portal.set(organisation.address.clone());
        self.organisation = Some(organisation.clone());
        self.edit_search_text(|input| input.set(String::new()));
        self.organisations_open = false;
        self.error = None;
    }

    pub(super) fn edit_address(&mut self, edit: impl FnOnce(&mut TextField)) {
        edit(&mut self.portal);
        self.organisation = None;
        self.error = None;
    }

    pub(super) fn edit_search_text(&mut self, edit: impl FnOnce(&mut TextField)) {
        let before = self.organisation_search.value.clone();
        edit(&mut self.organisation_search);
        if self.organisation_search.value != before {
            self.organisation_selected = 0;
            self.organisation_scroll.scroll_to_top_of_item(0);
            self.organisations_open = !self.organisation_search.value.is_empty();
        }
    }

    pub(super) fn move_search_cursor(&mut self, edit: impl FnOnce(&mut TextField)) {
        edit(&mut self.organisation_search);
    }

    pub(super) fn move_selection(&mut self, delta: isize, len: usize) {
        if len == 0 {
            self.organisation_selected = 0;
            return;
        }
        let current = self.organisation_selected.min(len - 1) as isize;
        self.organisation_selected = (current + delta).clamp(0, len as isize - 1) as usize;
        self.organisation_scroll
            .scroll_to_item(self.organisation_selected);
    }

    pub(super) fn draft(&self) -> ServerDraft {
        ServerDraft {
            mode: self.mode,
            target: self.target.clone(),
            name: self.name.value.clone(),
            portal: self.portal.value.clone(),
            organisation: self.organisation.clone(),
        }
    }
}

pub(super) fn organisation_profile_name(config: &Config, organisation: &Organisation) -> String {
    let name = organisation.name.trim();
    if config.profiles.iter().any(|profile| profile.name == name) {
        config.unique_profile_name()
    } else {
        name.to_string()
    }
}

pub(super) struct DeleteDialog {
    pub(super) name: String,
    pub(super) error: Option<String>,
}

pub(super) enum Dialog {
    Editor(Box<ServerForm>),
    Delete(DeleteDialog),
}
