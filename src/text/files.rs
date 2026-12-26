//! File names, kinds and sizes.

/// Kinds Windows would run instead of show. They can be saved, not opened.
const PROGRAMS: [&str; 36] = [
    "exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "bat", "cmd", "com", "scr", "pif",
    "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "cpl", "msc", "jar", "lnk", "url", "reg", "inf",
    "dll", "sys", "gadget", "chm", "iso", "img", "vhd", "vhdx",
];

/// What goes into a file name here: no folders, no hidden marks that make
/// "exe" read as "pdf", nothing Windows refuses.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !is_hidden(*c))
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "file".into();
    }
    let ending = extension(clean);
    let stem = &clean[..clean.len() - if ending.is_empty() { 0 } else { ending.len() + 1 }];
    let stem: String = stem.chars().take(90).collect();
    if ending.is_empty() { stem } else { format!("{stem}.{ending}") }
}

fn is_hidden(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// The ending in small letters, without the dot; empty if there is none.
pub fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() && (1..=12).contains(&ending.len()) => ending.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// A name as shown in a list. In an Arabic name the ending, with any number
/// before it, is kept in one piece; otherwise "2026.pdf" reads "pdf.2026".
pub fn shown_name(name: &str) -> String {
    let is_arabic = |c: char| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FEFC}');
    let Some((at, last)) = name.char_indices().rev().find(|(_, c)| is_arabic(*c)) else { return name.to_owned() };
    let (arabic, rest) = name.split_at(at + last.len_utf8());
    let ending = rest.trim_start_matches([' ', '_', '-']);
    if ending.is_empty() || ending.starts_with('.') {
        return name.to_owned();
    }
    let gap = &rest[..rest.len() - ending.len()];
    format!("{arabic}{gap}\u{2066}{ending}\u{2069}")
}

pub fn is_program(name: &str) -> bool {
    PROGRAMS.contains(&extension(name).as_str())
}

pub fn is_photo(name: &str) -> bool {
    ["jpg", "jpeg", "png", "webp", "bmp", "gif", "heic", "heif", "tif", "tiff"].contains(&extension(name).as_str())
}

pub fn is_video(name: &str) -> bool {
    ["mp4", "m4v", "mov", "3gp", "mkv", "avi", "wmv", "webm"].contains(&extension(name).as_str())
}

pub fn mime_type(name: &str) -> &'static str {
    match extension(name).as_str() {
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "rar" => "application/vnd.rar",
        "7z" => "application/x-7z-compressed",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_marks_cannot_disguise_a_program() {
        // Shown by Windows as "reportexe.pdf" when the mark is left in.
        let name = safe_name("report\u{202E}fdp.exe");
        assert_eq!(name, "reportfdp.exe");
        assert!(is_program(&name) && is_program("A.EXE") && is_program("x.pdf.lnk"));
        assert!(!is_program("report.pdf") && !is_program("exe"));
    }

    #[test]
    fn names_cannot_leave_their_folder() {
        for (given, kept) in [
            ("../../start.pdf", "start.pdf"),
            ("C:\\Windows\\a.txt", "a.txt"),
            ("تقرير نهائي.pdf", "تقرير نهائي.pdf"),
            ("a:b?.docx", "a_b_.docx"),
            ("name. . ", "name"),
            ("..", "file"),
            ("", "file"),
        ] {
            assert_eq!(safe_name(given), kept, "{given}");
        }
        let long = safe_name(&format!("{}.pdf", "ط".repeat(500)));
        assert!(long.ends_with(".pdf") && long.chars().count() == 94);
    }

    #[test]
    fn an_ending_with_a_number_stays_in_one_piece() {
        assert_eq!(shown_name("تقرير 2026.pdf"), "تقرير \u{2066}2026.pdf\u{2069}");
        for name in ["report 2026.pdf", "تقرير.pdf", ""] {
            assert_eq!(shown_name(name), name);
        }
    }

    #[test]
    fn sizes_are_short() {
        let shown: Vec<_> = [12, 34_500, 2_340_000, 1_250_000_000].into_iter().map(size_text).collect();
        assert_eq!(shown, ["12 B", "34 KB", "2.3 MB", "1.25 GB"]);
    }
}
