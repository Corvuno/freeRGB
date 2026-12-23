//! Before installing, setup looks for a newer signed release on GitHub. If one
//! exists, the user can download it (SHA-256 and Ed25519 verified by
//! `freergb-update`) and start it instead of this one.

use freergb_update::Update;

/// `done` runs on a worker thread. A failed check (offline) counts as "none".
pub fn check(done: impl FnOnce(Option<Update>) + Send + 'static) {
    if std::env::var_os("FREERGB_SETUP_NO_UPDATE").is_some() {
        return;
    }
    std::thread::spawn(move || done(freergb_update::check().ok().flatten()));
}

/// Downloads, verifies and starts the newer setup.
pub fn fetch(update: Update, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    std::thread::spawn(move || {
        let dir = std::env::temp_dir().join("freeRGB-setup-update");
        let result = freergb_update::download(&update, &dir)
            .and_then(|path| freergb_update::install_verified(&path, &update));
        done(result);
    });
}
