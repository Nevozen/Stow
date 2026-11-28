use serde::Serialize;

pub type Result<T> = std::result::Result<T, Fault>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Fault {
    pub code: &'static str,
    pub message: &'static str,
}

impl Fault {
    pub const fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }

    pub const LIBRARY: Self = Self::new(
        "library_unavailable",
        "Stow could not access its local library. Check that the app data folder is writable.",
    );
    pub const NEWER_LIBRARY: Self = Self::new(
        "newer_library",
        "This library was saved by a newer version of Stow. Reopen it with that version.",
    );
    pub const ALREADY_OPEN: Self = Self::new(
        "already_open",
        "This library is already open in another Stow window. Close that window before reopening it here.",
    );
    pub const NOT_FOUND: Self = Self::new("not_found", "This entry is no longer in the library.");
    pub const INVALID_NAME: Self = Self::new(
        "invalid_name",
        "Enter a name of 1 to 120 characters without control characters.",
    );
    pub const INVALID_URL: Self = Self::new(
        "invalid_url",
        "Enter a valid HTTP or HTTPS link without a username or password.",
    );
    pub const DUPLICATE: Self = Self::new("duplicate", "This link is already in the batch.");
    pub const CONFIRM_DELETE: Self = Self::new(
        "confirm_delete",
        "This batch contains saved links. Confirm before deleting it.",
    );
    pub const OPEN_BROWSER: Self = Self::new(
        "open_browser",
        "Stow could not open the default browser. You can still copy the link.",
    );
}

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::QueryReturnedNoRows => Self::NOT_FOUND,
            _ => Self::LIBRARY,
        }
    }
}
