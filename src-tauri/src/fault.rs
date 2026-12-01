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
    pub const STORAGE: Self = Self::new(
        "storage",
        "Stow could not write or verify the file in the download folder.",
    );
    pub const DIRECTORY_PERMISSION: Self = Self::new(
        "directory_permission",
        "Stow does not have permission to write to the download folder.",
    );
    pub const DIRECTORY_CHANGED: Self = Self::new(
        "directory_changed",
        "The download folder no longer resolves to the selected location. Check Settings and retry.",
    );
    pub const ENGINE: Self = Self::new("engine_unavailable", "The download engine is unavailable.");
    pub const NETWORK: Self = Self::new("network", "The connection failed or stopped responding.");
    pub const HTTP_PERMISSION: Self = Self::new(
        "http_permission",
        "The server requires permission. Try opening the link in your browser.",
    );
    pub const HTTP_MISSING: Self =
        Self::new("http_missing", "The server could not find this file.");
    pub const HTTP_STATUS: Self = Self::new(
        "http_status",
        "The server did not return a downloadable file.",
    );
    pub const HTTP_ENCODING: Self = Self::new(
        "http_encoding",
        "The server sent an unsupported response encoding.",
    );
    pub const BROWSER: Self = Self::new(
        "requires_browser",
        "This site returned a page rather than a file. Continue in your browser to download it.",
    );
    pub const NO_BROWSER: Self = Self::new(
        "no_browser",
        "Stow couldn't find Chrome, Edge, or Brave on this computer.",
    );
    pub const BROWSER_SETUP: Self = Self::new(
        "browser_setup",
        "Stow couldn't connect itself to your browsers. Try again, or follow the manual steps in the README.",
    );
    pub const BROWSER_BRIDGE: Self = Self::new(
        "browser_bridge",
        "Stow could not connect to the browser companion.",
    );
    pub const BROWSER_BUSY: Self = Self::new(
        "browser_busy",
        "Finish or dismiss the current browser handoff before starting another.",
    );
    pub const BROWSER_LOST: Self = Self::new(
        "browser_lost",
        "Stow lost the browser transfer. Check your browser's Downloads.",
    );
    pub const BROWSER_FAILED: Self = Self::new(
        "browser_failed",
        "The browser stopped this download. Check your browser's Downloads for details.",
    );
    pub const RANGE_CHANGED: Self = Self::new(
        "range_changed",
        "The server did not confirm the same file, so the downloaded part can't be reused. Start over to download it again.",
    );
    pub const PARTIAL_MISSING: Self = Self::new(
        "partial_missing",
        "The downloaded part of this file is gone. Start over to download it again.",
    );
    pub const SERVER_BUSY: Self = Self::new(
        "server_busy",
        "The server is busy or temporarily unavailable.",
    );
    pub const INCOMPLETE: Self = Self::new(
        "incomplete_file",
        "The received file did not match the server's declared size.",
    );
    pub const INTERRUPTED: Self =
        Self::new("interrupted", "Stow stopped before this download finished.");
    pub const JOB_STATE: Self = Self::new(
        "job_state",
        "The transfer has changed. Refresh and try again.",
    );
    pub const ITEM_BUSY: Self = Self::new(
        "item_busy",
        "Cancel active transfers before removing these links.",
    );
    pub const STARTUP: Self =
        Self::new("startup", "Stow couldn't update the Windows startup entry.");
    pub const UPDATE_CHECK: Self = Self::new(
        "update_check",
        "Stow couldn't check for updates. Check your connection and try again.",
    );
    pub const UPDATE_INSTALL: Self = Self::new(
        "update_install",
        "Stow couldn't download or verify this update. The app is unchanged; try again later.",
    );
    pub const UPDATE_NONE: Self = Self::new(
        "update_none",
        "There is no update ready to install. Check for updates first.",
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
