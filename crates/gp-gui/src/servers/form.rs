use super::*;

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
            FormMode::Add => "The new profile becomes active and saves to the Portalis config.",
            FormMode::Rename => "Only the profile name changes; its settings stay as they are.",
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

    pub(super) fn placeholder(self) -> &'static str {
        match self {
            EditorField::Name => "Server name",
            EditorField::Portal => "vpn.example.com (optional)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProfileDraft {
    pub(super) mode: FormMode,
    pub(super) target: String,
    pub(super) name: String,
    pub(super) portal: String,
}

pub(super) struct ProfileForm {
    pub(super) mode: FormMode,
    target: String,
    pub(super) name: TextField,
    pub(super) portal: TextField,
    pub(super) error: Option<String>,
}

impl ProfileForm {
    pub(super) fn add() -> Self {
        Self {
            mode: FormMode::Add,
            target: String::new(),
            name: TextField::new(String::new()),
            portal: TextField::new(String::new()),
            error: None,
        }
    }

    pub(super) fn rename(name: &str) -> Self {
        Self {
            mode: FormMode::Rename,
            target: name.to_string(),
            name: TextField::new(name.to_string()),
            portal: TextField::new(String::new()),
            error: None,
        }
    }

    pub(super) fn ensure_focus(&mut self, cx: &App) {
        self.name.ensure_focus(cx);
        self.portal.ensure_focus(cx);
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

    pub(super) fn draft(&self) -> ProfileDraft {
        ProfileDraft {
            mode: self.mode,
            target: self.target.clone(),
            name: self.name.value.clone(),
            portal: self.portal.value.clone(),
        }
    }
}

pub(super) struct DeleteDialog {
    pub(super) name: String,
    pub(super) error: Option<String>,
}

pub(super) enum Dialog {
    Editor(ProfileForm),
    Delete(DeleteDialog),
}
