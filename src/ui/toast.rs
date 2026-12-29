//! Windows' own notices, which can be answered where they appear.

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::{HSTRING, IInspectable, Interface, Result, w};

/// Under this name Windows knows the program; setup gives it to the shortcut.
pub const APP_ID: &str = "RustyWhats.App";
/// Notices still on the screen must not be dropped.
const KEPT: usize = 8;

/// What was done with a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Open,
    Reply(String),
    Read,
}

pub struct Toasts {
    notifier: ToastNotifier,
    shown: Vec<ToastNotification>,
}

/// Text inside the notice's description.
fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn describe(title: &str, text: &str, can_reply: bool) -> String {
    let actions = match can_reply {
        true => {
            "<actions><input id=\"reply\" type=\"text\" placeHolderContent=\"Write an answer\"/>\
             <action content=\"Send\" arguments=\"send\" hint-inputId=\"reply\"/>\
             <action content=\"Mark as read\" arguments=\"read\"/></actions>"
        }
        false => "",
    };
    format!(
        "<toast launch=\"open\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>{actions}</toast>",
        safe(title),
        safe(text)
    )
}

fn answer(args: &ToastActivatedEventArgs) -> Result<Answer> {
    Ok(match args.Arguments()?.to_string_lossy().as_str() {
        "send" => {
            let written = args.UserInput()?.Lookup(&HSTRING::from("reply"))?.cast::<IPropertyValue>()?.GetString()?;
            match written.to_string_lossy().trim() {
                "" => Answer::Open,
                text => Answer::Reply(text.to_owned()),
            }
        }
        "read" => Answer::Read,
        _ => Answer::Open,
    })
}

impl Toasts {
    /// Nothing where Windows does not offer them.
    pub fn new() -> Option<Self> {
        let name: Vec<u16> = "RustyWhats\0".encode_utf16().collect();
        unsafe {
            // Without this Windows would show the id in place of the name.
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Classes\\AppUserModelId\\RustyWhats.App"),
                w!("DisplayName"),
                REG_SZ.0,
                Some(name.as_ptr().cast()),
                (name.len() * 2) as u32,
            );
            SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID)).ok()?;
        }
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID)).ok()?;
        Some(Self { notifier, shown: Vec::new() })
    }

    /// `answered` runs on another thread.
    pub fn show(&mut self, title: &str, text: &str, can_reply: bool, answered: impl Fn(Answer) + Send + Sync + 'static) -> Result<()> {
        let about = XmlDocument::new()?;
        about.LoadXml(&HSTRING::from(describe(title, text, can_reply)))?;
        let toast = ToastNotification::CreateToastNotification(&about)?;
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
            if let Some(args) = args.as_ref().and_then(|args| args.cast::<ToastActivatedEventArgs>().ok()) {
                answered(answer(&args).unwrap_or(Answer::Open));
            }
            Ok(())
        }))?;
        self.notifier.Show(&toast)?;
        self.shown.push(toast);
        if self.shown.len() > KEPT {
            self.shown.remove(0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_write_cannot_change_the_notice() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        for text in ["</text><action/>", "a & b \"c\" \u{1}\u{8}", "سلام\nعليكم"] {
            let about = XmlDocument::new().unwrap();
            about.LoadXml(&HSTRING::from(describe(text, text, true))).unwrap();
            assert_eq!(about.GetElementsByTagName(&HSTRING::from("text")).unwrap().Length().unwrap(), 2);
            assert_eq!(about.GetElementsByTagName(&HSTRING::from("action")).unwrap().Length().unwrap(), 2);
        }
    }
}
