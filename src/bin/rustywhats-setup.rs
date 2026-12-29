//! Installs RustyWhats for one user, and removes it again. No administrator
//! is needed, and nothing outside the user's own folders is touched.
//!
//! The same program makes the setup file: `rustywhats-setup --pack out.exe
//! rustywhats.exe LICENSE …` writes itself with those files behind it.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::Compression::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, KF_FLAG_CREATE,
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, w};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const NAME: &str = "RustyWhats";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP: &str = "rustywhats.exe";
const REMOVER: &str = "uninstall.exe";
const LINK: &str = "RustyWhats.lnk";
const MARK: &[u8; 8] = b"RWSETUP1";
const ENTRY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RustyWhats");
/// The names of its data folder, now and before the program was renamed.
const DATA: [&str; 2] = ["RustyWhats", "Mirsal"];

struct File {
    name: String,
    data: Vec<u8>,
}

fn main() {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match given.first().and_then(|first| first.to_str()) {
        Some("--pack") if given.len() > 2 => make_setup(given[1].as_ref(), &given[2..]),
        Some("--uninstall") => uninstall(),
        None => install(),
        Some(_) => Err("Unknown option.".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        tell(TD_ERROR_ICON, "Something went wrong", &error.to_string());
        std::process::exit(1);
    }
}

// The setup file: this program, the files pressed together, and a short end
// that says how long those are.

fn join(files: &[File]) -> Vec<u8> {
    let mut all = Vec::new();
    for File { name, data } in files {
        all.extend((name.len() as u32).to_le_bytes());
        all.extend(name.as_bytes());
        all.extend((data.len() as u64).to_le_bytes());
        all.extend(data);
    }
    all
}

fn split(mut all: &[u8]) -> Option<Vec<File>> {
    fn take<'a>(all: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
        let (part, rest) = all.split_at_checked(count)?;
        *all = rest;
        Some(part)
    }
    let mut files = Vec::new();
    while !all.is_empty() {
        let length = u32::from_le_bytes(take(&mut all, 4)?.try_into().ok()?) as usize;
        let name = String::from_utf8(take(&mut all, length)?.to_vec()).ok()?;
        let length = usize::try_from(u64::from_le_bytes(take(&mut all, 8)?.try_into().ok()?)).ok()?;
        let data = take(&mut all, length)?.to_vec();
        // A name must stay inside the folder it is written to.
        if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
            return None;
        }
        files.push(File { name, data });
    }
    Some(files)
}

fn press(data: &[u8]) -> Result<Vec<u8>> {
    let mut packed = vec![0u8; data.len() + data.len() / 8 + 1024];
    let mut length = 0;
    unsafe {
        let mut press = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut press)?;
        let done = Compress(press, Some(data.as_ptr().cast()), data.len(), Some(packed.as_mut_ptr().cast()), packed.len(), &mut length);
        let _ = CloseCompressor(press);
        done?;
    }
    packed.truncate(length);
    Ok(packed)
}

fn unpress(packed: &[u8], length: usize) -> Result<Vec<u8>> {
    let mut data = vec![0u8; length];
    let mut written = 0;
    unsafe {
        let mut press = DECOMPRESSOR_HANDLE::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut press)?;
        let done = Decompress(press, Some(packed.as_ptr().cast()), packed.len(), Some(data.as_mut_ptr().cast()), length, Some(&mut written));
        let _ = CloseDecompressor(press);
        done?;
    }
    if written == length { Ok(data) } else { Err("The setup file is damaged. Download it again.".into()) }
}

/// Splits a setup file into the program itself and the files behind it.
fn open_setup(whole: &[u8]) -> Result<(&[u8], Option<Vec<File>>)> {
    let Some((rest, end)) = whole.split_last_chunk::<24>().filter(|(_, end)| end[16..] == *MARK) else {
        return Ok((whole, None));
    };
    let number = |at: usize| u64::from_le_bytes(std::array::from_fn(|byte| end[at + byte])) as usize;
    let damaged = "The setup file is damaged. Download it again.";
    let start = rest.len().checked_sub(number(0)).ok_or(damaged)?;
    let files = split(&unpress(&rest[start..], number(8))?).ok_or(damaged)?;
    Ok((&rest[..start], Some(files)))
}

fn setup_bytes(program: &[u8], files: &[File]) -> Result<Vec<u8>> {
    let all = join(files);
    let packed = press(&all)?;
    let mut out = program.to_vec();
    out.extend(&packed);
    out.extend((packed.len() as u64).to_le_bytes());
    out.extend((all.len() as u64).to_le_bytes());
    out.extend(MARK);
    Ok(out)
}

fn make_setup(out: &Path, given: &[OsString]) -> Result<()> {
    let read = |path: &OsString| -> Result<File> {
        let path = Path::new(path);
        let name = path.file_name().and_then(|name| name.to_str()).ok_or("a file without a name")?;
        Ok(File { name: name.into(), data: std::fs::read(path)? })
    };
    let files = given.iter().map(read).collect::<Result<Vec<_>>>()?;
    let own = std::fs::read(std::env::current_exe()?)?;
    let (program, _) = open_setup(&own)?;
    std::fs::write(out, setup_bytes(program, &files)?)?;
    Ok(())
}

// Installing.

fn install() -> Result<()> {
    let own = std::fs::read(std::env::current_exe()?)?;
    let (program, files) = open_setup(&own)?;
    let files = files.ok_or("This file holds no program to install.")?;
    let folder = known(&FOLDERID_UserProgramFiles)?.join(NAME);
    let before = folder.join(APP).exists();
    let running = running();
    let title = format!("{} {NAME} {VERSION}", if before { "Update to" } else { "Install" });
    let mut text = format!("It goes into {}, for you alone. Your chats stay as they are.", folder.display());
    if running.is_some() {
        text += "\n\nRustyWhats is open now and will be closed first.";
    }
    let button = if before { "Update" } else { "Install" };
    let (go, desktop) = ask(&title, &text, button, "Put a shortcut on the desktop", true);
    if !go {
        return Ok(());
    }
    close_running(running)?;
    std::fs::create_dir_all(&folder)?;
    let mut size = program.len();
    for File { name, data } in &files {
        size += data.len();
        put(&folder.join(name), data)?;
    }
    put(&folder.join(REMOVER), program)?;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let app = folder.join(APP);
    shortcut(&known(&FOLDERID_Programs)?.join(LINK), &app)?;
    if desktop {
        shortcut(&known(&FOLDERID_Desktop)?.join(LINK), &app)?;
    }
    register(ENTRY, &folder, size)?;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    let done = "You find it in the Start menu. To remove it, open Settings, Apps, Installed apps.";
    if ask("RustyWhats is installed", done, "Open RustyWhats", "", false).0 {
        std::process::Command::new(app).current_dir(&folder).spawn()?;
    }
    Ok(())
}

/// Writes beside the old file first, so a full disk leaves that one working.
fn put(path: &Path, data: &[u8]) -> Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, data)?;
    let moved = std::fs::rename(&beside, path);
    if moved.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    moved.map_err(|error| format!("{} could not be replaced: {error}", path.display()).into())
}

fn known(folder: &GUID) -> Result<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(folder, KF_FLAG_CREATE, None)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(path?.into())
    }
}

fn shortcut(link: &Path, target: &Path) -> Result<()> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target))?;
        if let Some(folder) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(folder))?;
        }
        shell.SetDescription(w!("WhatsApp without the browser inside"))?;
        // Under this id Windows shows its notices with name and symbol.
        let about: IPropertyStore = shell.cast()?;
        about.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from("RustyWhats.App"))?;
        about.Commit()?;
        shell.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)?;
    }
    Ok(())
}

/// What Windows shows under "Installed apps".
fn register(entry: PCWSTR, folder: &Path, size: usize) -> Result<()> {
    let mut key = HKEY::default();
    let app = folder.join(APP);
    let remover = format!("\"{}\" --uninstall", folder.join(REMOVER).display());
    let texts = [
        (w!("DisplayName"), NAME.to_owned()),
        (w!("DisplayVersion"), VERSION.to_owned()),
        (w!("Publisher"), "RustyWhats".to_owned()),
        (w!("DisplayIcon"), app.display().to_string()),
        (w!("InstallLocation"), folder.display().to_string()),
        (w!("UninstallString"), remover),
        (w!("URLInfoAbout"), "https://github.com/xScropy/rustywhats".to_owned()),
    ];
    let numbers = [(w!("EstimatedSize"), (size / 1024) as u32), (w!("NoModify"), 1), (w!("NoRepair"), 1)];
    unsafe {
        RegCreateKeyW(HKEY_CURRENT_USER, entry, &mut key).ok()?;
        let mut result = ERROR_SUCCESS;
        for (name, text) in texts {
            let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            result = if result == ERROR_SUCCESS { RegSetValueExW(key, name, None, REG_SZ, Some(&bytes)) } else { result };
        }
        for (name, number) in numbers {
            result = if result == ERROR_SUCCESS { RegSetValueExW(key, name, None, REG_DWORD, Some(&number.to_le_bytes())) } else { result };
        }
        let _ = RegCloseKey(key);
        result.ok()?;
    }
    Ok(())
}

// The copy that may be open.

fn running() -> Option<HWND> {
    let mut found = None;
    unsafe extern "system" fn look(hwnd: HWND, found: LPARAM) -> BOOL {
        let mut name = [0u16; 64];
        let length = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
        let name = String::from_utf16_lossy(&name[..length]);
        if name == "RustyWhatsMain" || name == "MirsalMain" {
            // The caller waits for this to end, with nothing else using it.
            unsafe { *(found.0 as *mut Option<HWND>) = Some(hwnd) };
            return false.into();
        }
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
    found
}

/// Asks it to end, which lets it finish writing. An older one does not know
/// the question and is stopped; its chats survive that as they do a crash.
fn close_running(window: Option<HWND>) -> Result<()> {
    let Some(window) = window else { return Ok(()) };
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, id) else { return Ok(()) };
        let quit = RegisterWindowMessageW(w!("RustyWhatsQuit"));
        let _ = PostMessageW(Some(window), quit, WPARAM(0), LPARAM(0));
        if WaitForSingleObject(process, 6_000) != WAIT_OBJECT_0 {
            let _ = TerminateProcess(process, 0);
            WaitForSingleObject(process, 5_000);
        }
        let _ = CloseHandle(process);
    }
    Ok(())
}

// Removing.

fn uninstall() -> Result<()> {
    let own = std::env::current_exe()?;
    let folder = own.parent().ok_or("no folder")?.to_owned();
    if !folder.join(APP).exists() {
        return Err("RustyWhats is not in this folder.".into());
    }
    let running = running();
    let text = "Your chats stay on this computer unless you tick the box. Your phone keeps everything either way. \
                To unlink this computer, use Linked devices on your phone.";
    let (go, chats) = ask("Remove RustyWhats?", text, "Remove", "Also delete my chats from this computer", false);
    if !go {
        return Ok(());
    }
    close_running(running)?;
    for place in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        let _ = std::fs::remove_file(known(place)?.join(LINK));
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY);
    }
    if chats {
        let base = known(&FOLDERID_LocalAppData)?;
        for name in DATA {
            delete_data(&base.join(name))?;
        }
    }
    clear_folder(&folder, &own)?;
    tell(TD_INFORMATION_ICON, "RustyWhats is removed", "Thank you for trying it.");
    Ok(())
}

/// Only a folder that really holds chats goes.
fn delete_data(folder: &Path) -> Result<()> {
    if folder.join("chats.db").exists() || folder.join("accounts.txt").exists() {
        std::fs::remove_dir_all(folder)?;
    }
    Ok(())
}

/// Deletes what setup put there, and the folder if nothing else is in it. A
/// program cannot delete itself while it runs, but it can be moved away.
fn clear_folder(folder: &Path, own: &Path) -> Result<()> {
    let ours = [APP, "LICENSE", "NotoColorEmoji-LICENSE.txt", "THIRD-PARTY-LICENSES.txt"];
    let started = Instant::now();
    while std::fs::remove_file(folder.join(APP)).is_err() && folder.join(APP).exists() {
        if started.elapsed() > Duration::from_secs(5) {
            return Err("RustyWhats is still open. Close it and try again.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    for name in ours {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let away = std::env::temp_dir().join(format!("rustywhats-removed-{}.exe", std::process::id()));
    if own.starts_with(folder) {
        let _ = std::fs::rename(own, away);
    }
    let _ = std::fs::remove_dir(folder);
    Ok(())
}

// Questions.

/// Returns whether the button was pressed, and whether the box was ticked.
fn ask(title: &str, text: &str, button: &str, tick: &str, ticked: bool) -> (bool, bool) {
    const GO: i32 = 100;
    let (title, text, button, tick) = (HSTRING::from(title), HSTRING::from(text), HSTRING::from(button), HSTRING::from(tick));
    let buttons = [TASKDIALOG_BUTTON { nButtonID: GO, pszButtonText: PCWSTR(button.as_ptr()) }];
    let mut config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT,
        dwCommonButtons: TDCBF_CLOSE_BUTTON,
        pszWindowTitle: w!("RustyWhats Setup"),
        pszMainInstruction: PCWSTR(title.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: GO,
        ..Default::default()
    };
    if !tick.is_empty() {
        config.pszVerificationText = PCWSTR(tick.as_ptr());
        if ticked {
            config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT | TDF_VERIFICATION_FLAG_CHECKED;
        }
    }
    config.Anonymous1.pszMainIcon = TD_INFORMATION_ICON;
    let (mut pressed, mut is_ticked) = (0, BOOL::default());
    let shown = unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, Some(&mut is_ticked)) };
    (shown.is_ok() && pressed == GO, is_ticked.as_bool())
}

fn tell(icon: PCWSTR, title: &str, text: &str) {
    let (title, text) = (HSTRING::from(title), HSTRING::from(text));
    let _ = unsafe { TaskDialog(None, None, w!("RustyWhats Setup"), &title, &text, TDCBF_CLOSE_BUTTON, icon, None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, data: &[u8]) -> File {
        File { name: name.into(), data: data.into() }
    }

    #[test]
    fn what_was_packed_comes_out_the_same() {
        let large: Vec<u8> = (0..300_000u32).flat_map(|at| (at / 7).to_le_bytes()).collect();
        let whole = setup_bytes(b"PROGRAM", &[file("a.exe", &large), file("ملف", b"")]).unwrap();
        assert!(whole.len() < large.len());
        let (program, files) = open_setup(&whole).unwrap();
        let files = files.unwrap();
        assert_eq!((program, files.len()), (&b"PROGRAM"[..], 2));
        assert!(files[0].data == large && files[1].name == "ملف" && files[1].data.is_empty());
        assert!(open_setup(b"PROGRAM").unwrap().1.is_none());
    }

    #[test]
    fn a_damaged_file_or_a_name_that_leads_elsewhere_is_refused() {
        let mut whole = setup_bytes(b"P", &[file("a", &[5; 5_000])]).unwrap();
        let end = whole.len();
        whole[end - 24..end - 16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(open_setup(&whole).is_err());
        for name in ["..\\x", "a/b", "C:x", "", ".hidden"] {
            assert!(split(&join(&[file(name, b"1")])).is_none(), "{name}");
        }
        assert!(split(&[9, 0, 0, 0, 1]).is_none());
    }

    #[test]
    fn windows_is_told_how_to_open_and_remove_it() {
        const TEST: PCWSTR = w!("Software\\RustyWhatsSetupTest");
        let folder = std::env::temp_dir().join(format!("rustywhats-link-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        put(&folder.join(APP), b"1").unwrap();
        shortcut(&folder.join(LINK), &folder.join(APP)).unwrap();
        assert!(folder.join(LINK).exists());
        register(TEST, &folder, 4_096_000).unwrap();
        let mut text = [0u16; 400];
        let mut size = size_of_val(&text) as u32;
        let read = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, TEST, w!("UninstallString"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size))
        };
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, TEST).ok().unwrap() };
        assert!(read.is_ok());
        let text = String::from_utf16_lossy(&text[..size as usize / 2 - 1]);
        assert_eq!(text, format!("\"{}\" --uninstall", folder.join(REMOVER).display()));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn removing_leaves_what_is_not_ours() {
        let folder = std::env::temp_dir().join(format!("rustywhats-setup-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in [APP, "LICENSE", REMOVER, "mine.txt"] {
            put(&folder.join(name), b"1").unwrap();
        }
        delete_data(&folder).unwrap();
        clear_folder(&folder, &folder.join(REMOVER)).unwrap();
        let left: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|entry| entry.file_name()).collect();
        assert_eq!(left, ["mine.txt"]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
