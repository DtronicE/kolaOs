//! Desktop notifications, bilingual (English + Kiswahili) because the target
//! users are Tanzanian secondary-school students.
use std::process::{Command, Stdio};

#[derive(Clone, Copy)]
pub enum Urgency {
    Normal,
    Critical,
}

/// Show a notification via `notify-send` (served by dunst). Never fails: a
/// missing notifier only means the message goes to stderr alone.
pub fn notify(en: &str, sw: &str, urgency: Urgency) {
    eprintln!("notify: {} | {}", en, sw);
    let u = match urgency {
        Urgency::Normal => "normal",
        Urgency::Critical => "critical",
    };
    let body = format!("{}\n{}", en, sw);
    let _ = Command::new("notify-send")
        .args(["-a", "Kola OS", "-u", u, "-t", "10000", "Kola OS", &body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
