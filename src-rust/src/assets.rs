//! Bundled assets (sound, fonts, default icon) and icon extraction.
//!
//! Assets live next to the exe:
//!   assets/sound/notification.wav
//!   assets/font/JetBrainsMono-ExtraBold.ttf   (title)
//!   assets/font/JetBrainsMono-Regular.ttf     (message)
//!   assets/img/claude.ico                     (fallback icon)

use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{AddFontResourceExW, RemoveFontResourceExW, FR_PRIVATE};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, LoadImageW, HICON, IMAGE_ICON, LR_LOADFROMFILE, MB_ICONASTERISK,
};

use crate::util::encode_wide;

pub const FALLBACK_FONT: &str = "Segoe UI";

pub struct Assets {
    dir: PathBuf,
}

impl Assets {
    /// Assets directory next to the running exe.
    pub fn locate() -> Assets {
        let exe = std::env::current_exe().unwrap_or_default();
        let dir = exe.parent().unwrap_or(Path::new(".")).join("assets");
        Assets { dir }
    }

    fn existing(&self, rel: &str) -> Option<PathBuf> {
        let p = self.dir.join(rel);
        p.is_file().then_some(p)
    }

    pub fn sound(&self) -> Option<PathBuf> {
        self.existing("sound/notification.wav")
    }

    pub fn title_font(&self) -> Option<PathBuf> {
        self.existing("font/JetBrainsMono-ExtraBold.ttf")
    }

    pub fn body_font(&self) -> Option<PathBuf> {
        self.existing("font/JetBrainsMono-Regular.ttf")
    }

    pub fn default_icon(&self) -> Option<PathBuf> {
        self.existing("img/claude.ico")
    }
}

/// A font file registered privately for this process; unregistered on drop.
pub struct LoadedFont {
    path: Vec<u16>,
    /// GDI face name to pass to CreateFontW.
    pub family: String,
}

impl LoadedFont {
    pub fn load(path: &Path) -> Option<LoadedFont> {
        let family = std::fs::read(path).ok().and_then(|d| ttf_family_name(&d))?;
        let wide = encode_wide(&path.to_string_lossy());
        let added = unsafe { AddFontResourceExW(PCWSTR(wide.as_ptr()), FR_PRIVATE, None) };
        (added > 0).then_some(LoadedFont { path: wide, family })
    }
}

impl Drop for LoadedFont {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveFontResourceExW(PCWSTR(self.path.as_ptr()), FR_PRIVATE.0, None);
        }
    }
}

/// Family name GDI uses for a TrueType/OpenType font: name ID 1 from the
/// `name` table, Windows platform (3), preferring US English.
pub fn ttf_family_name(data: &[u8]) -> Option<String> {
    let u16_at = |o: usize| data.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| {
        data.get(o..o + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };

    let num_tables = u16_at(4)?;
    let name_off = (0..num_tables)
        .map(|i| 12 + 16 * i)
        .find(|&rec| data.get(rec..rec + 4) == Some(b"name"))
        .and_then(|rec| u32_at(rec + 8))?;

    let count = u16_at(name_off + 2)?;
    let strings = name_off + u16_at(name_off + 4)?;

    let mut best: Option<(bool, String)> = None;
    for i in 0..count {
        let r = name_off + 6 + 12 * i;
        let (platform, encoding, language, name_id) = (u16_at(r)?, u16_at(r + 2)?, u16_at(r + 4)?, u16_at(r + 6)?);
        if platform != 3 || encoding != 1 || name_id != 1 {
            continue;
        }
        let (len, off) = (u16_at(r + 8)?, u16_at(r + 10)?);
        let raw = data.get(strings + off..strings + off + len)?;
        let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        let name = String::from_utf16_lossy(&units);
        let en_us = language == 0x409;
        if best.as_ref().is_none_or(|(was_en, _)| en_us && !was_en) {
            best = Some((en_us, name));
        }
    }
    best.map(|(_, n)| n)
}

/// An owned HICON, destroyed on drop.
pub struct Icon(pub HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

/// Icon of an exe (index 0) at `size` px, so it isn't scaled up from 32px.
pub fn extract_icon(exe_path: &str, size: i32) -> Option<Icon> {
    if exe_path.is_empty() {
        return None;
    }
    let wide = encode_wide(exe_path);
    let mut icon = HICON::default();
    let ok = unsafe {
        SHDefExtractIconW(PCWSTR(wide.as_ptr()), 0, 0, Some(&mut icon), None, size as u32).is_ok()
    };
    (ok && !icon.is_invalid()).then_some(Icon(icon))
}

/// Load a .ico file at `size` px.
pub fn load_icon_file(path: &Path, size: i32) -> Option<Icon> {
    let wide = encode_wide(&path.to_string_lossy());
    let handle = unsafe {
        LoadImageW(None, PCWSTR(wide.as_ptr()), IMAGE_ICON, size, size, LR_LOADFROMFILE).ok()?
    };
    let icon = HICON(handle.0);
    (!icon.is_invalid()).then_some(Icon(icon))
}

/// Play the notification sound asynchronously, or the system beep without one.
pub fn play_sound(wav: Option<&Path>) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME};

    if let Some(path) = wav {
        let wide = encode_wide(&path.to_string_lossy());
        if unsafe { PlaySoundW(PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_ASYNC) }.as_bool() {
            return;
        }
    }
    unsafe {
        let _ = MessageBeep(MB_ICONASTERISK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_family_names() {
        let bold = include_bytes!("../../notifications/assets/font/JetBrainsMono-ExtraBold.ttf");
        let regular = include_bytes!("../../notifications/assets/font/JetBrainsMono-Regular.ttf");
        assert_eq!(ttf_family_name(bold).as_deref(), Some("JetBrains Mono ExtraBold"));
        assert_eq!(ttf_family_name(regular).as_deref(), Some("JetBrains Mono"));
    }

    #[test]
    fn garbage_is_not_a_font() {
        assert_eq!(ttf_family_name(b"not a font"), None);
        assert_eq!(ttf_family_name(&[]), None);
    }
}
