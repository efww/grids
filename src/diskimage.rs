use crate::*;
use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
use windows::Win32::Storage::Vhd::*;

// ---------- a disk image (.iso, .img) opens in its pane ----------
// Windows mounts a double-clicked image as a virtual DVD drive and shows it in an Explorer window of its own. As
// Finder does with a .dmg, and Total Commander and Directory Opus with archives, Grids mounts it the same way
// (read-only, it stays after Grids closes) and opens the drive in the pane it was opened from. Only where Windows
// itself would mount it: with another app set for the type, or mounting turned off by policy, the shell opens it as
// before; so it does when mounting fails. VHD / VHDX need administrator rights: left to the shell.

pub(crate) const WM_IMAGE: u32 = WM_APP + 87; // to main from a pane's callback: open the image in IMAGE
pub(crate) const WM_IMAGE_DONE: u32 = WM_APP + 88; // to main from the worker: lParam = Box<ImageDone>
const LETTER_WAIT: Duration = Duration::from_secs(10); // the drive letter comes a moment after the mount

struct ImageWait {
    path: String,
    pane: (usize, usize), // as UnlockWait's: the pane's window, and its pane_gen when the image was opened
}

struct ImageDone {
    path: String,
    drive: Option<u8>, // None: not mounted by Grids, handed to Windows
    opened: bool,      // false: Windows didn't take it either
}

thread_local! {
    static IMAGE: RefCell<Option<ImageWait>> = const { RefCell::new(None) }; // the latest pick only
}

// The letters (bit 0 = A) of the images opened this run: ejecting one takes its letter away, unlike a real CD's.
static IMAGE_DRIVES: AtomicU32 = AtomicU32::new(0);

pub(crate) fn image_drive(c: u8) -> bool {
    IMAGE_DRIVES.load(Ordering::Relaxed) >> (c - b'A') & 1 != 0
}

pub(crate) fn images_gone(went: u32) {
    IMAGE_DRIVES.fetch_and(!went, Ordering::Relaxed);
}

fn image_ext(path: &str) -> bool {
    matches!(ext_of(path).as_str(), "iso" | "img")
}

fn windows_progid(id: &str) -> bool {
    id.eq_ignore_ascii_case("Windows.IsoFile")
}

fn until_nul(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)])
}

// The app set for files of type `ext` (".iso") is Windows' own mounting.
unsafe fn windows_opens(ext: &str) -> bool {
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    let hr = AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_PROGID, &HSTRING::from(ext), PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut n);
    hr.is_ok() && windows_progid(&until_nul(&buf))
}

// Explorer's Mount verb is there and not hidden, as admins do to keep downloaded images from being mounted.
unsafe fn mount_allowed() -> bool {
    use windows::Win32::System::Registry::{RegCloseKey, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ, RRF_RT_ANY};
    let key = w!(r"Windows.IsoFile\shell\mount");
    let mut k = HKEY::default();
    if RegOpenKeyExW(HKEY_CLASSES_ROOT, key, None, KEY_READ, &mut k).is_err() {
        return false;
    }
    _ = RegCloseKey(k);
    let absent = |v: PCWSTR| RegGetValueW(HKEY_CLASSES_ROOT, key, v, RRF_RT_ANY, None, None, None) == ERROR_FILE_NOT_FOUND;
    absent(w!("ProgrammaticAccessOnly")) && absent(w!("LegacyDisable"))
}

/// `path` is a disk image that Windows would mount, already on this PC. The name first: other files cost no lookup.
pub(crate) unsafe fn mounts_here(path: &str) -> bool {
    image_ext(path) && windows_opens(&format!(".{}", ext_of(path))) && mount_allowed() && listed_online(path).is_none()
}

// From the pane's callback: only noted here, WM_IMAGE goes on. The same image again while it opens is one opening,
// for the pane it was last picked in. False: the shell opens it.
pub(crate) unsafe fn pick_image(i: usize, path: String) -> bool {
    let Some((main, h)) = app(|a| Some((a.main, a.panes.get(i)?.as_ref()?.hwnd))) else { return false };
    let again = IMAGE.with_borrow(|w| w.as_ref().is_some_and(|w| w.path == path));
    IMAGE.set(Some(ImageWait { path, pane: (h.0 as usize, pane_gen(i)) }));
    if again {
        return true;
    }
    let sent = PostMessageW(Some(main), WM_IMAGE, WPARAM(0), LPARAM(0)).is_ok();
    if !sent {
        IMAGE.set(None);
    }
    sent
}

// Marked as from the internet (zone 3) or a restricted site (4). A mark that can't be read counts as one.
fn from_internet(zone: std::io::Result<Option<Vec<u8>>>) -> bool {
    match zone {
        Ok(None) => false,
        Ok(Some(b)) => zone_info(&b).zone.is_none_or(|z| z >= 3),
        Err(_) => true,
    }
}

fn opening_note() -> &'static str {
    tr("Opening the disk image…", "디스크 이미지 여는 중…")
}

// WM_IMAGE: a downloaded image is asked about first (the shell, and its own warning, are not in between here), then a
// worker mounts it.
pub(crate) unsafe fn open_image(main: HWND) {
    let Some(path) = IMAGE.with_borrow(|w| w.as_ref().map(|w| w.path.clone())) else { return };
    let name = base_of(&path).to_string();
    if from_internet(read_zone(&path)) {
        let ask = tr("This disk image came from the internet. Open it?", "인터넷에서 받은 디스크 이미지입니다. 열까요?");
        if !ask_do(Some(main), "Grids", &format!("{ask}\n\n{name}"), tr("&Yes, open", "열기(&Y)"), tr2(NO_CANCEL), true, false) {
            IMAGE.set(None);
            return;
        }
    }
    app(|a| (a.note, a.lost) = (Some((opening_note().into(), Instant::now() + LETTER_WAIT + Duration::from_secs(5))), 0));
    update_status();
    let to = main.0 as usize;
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let drive = mount(&path);
        // no verb named, so the type's default one: it has "mount", no "open"
        let opened = drive.is_some() || shell_run(PCWSTR::null(), &path, None, false, "");
        if com {
            CoUninitialize();
        }
        // the box comes back if the message can't be posted (the window is gone)
        let ptr = Box::into_raw(Box::new(ImageDone { path, drive, opened }));
        if PostMessageW(Some(HWND(to as _)), WM_IMAGE_DONE, WPARAM(0), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr));
        }
    });
    if job.is_err() {
        IMAGE.set(None);
        fail(Fail::AddrCantOpen, &name);
    }
}

// Mounts the image, unless it is already: its drive letter, once the drive can be read.
unsafe fn mount(path: &str) -> Option<u8> {
    let kind = VIRTUAL_STORAGE_TYPE { DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT };
    let mut h = HANDLE::default();
    OpenVirtualDisk(&kind, &HSTRING::from(long_path(path)), VIRTUAL_DISK_ACCESS_READ, OPEN_VIRTUAL_DISK_FLAG_NONE, None, &mut h).ok().ok()?;
    let disk = || {
        let mut buf = [0u16; 260];
        let mut n = size_of_val(&buf) as u32;
        let ok = GetVirtualDiskPhysicalPath(h, &mut n, PWSTR(buf.as_mut_ptr())).is_ok();
        ok.then(|| until_nul(&buf))
    };
    let mut ours = false;
    let physical = disk().or_else(|| {
        let how = ATTACH_VIRTUAL_DISK_FLAG(ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY.0 | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME.0);
        ours = AttachVirtualDisk(h, None, how, 0, None, None).is_ok();
        disk()
    });
    let until = Instant::now() + LETTER_WAIT;
    let drive = physical.and_then(|physical| loop {
        let ready = |c: &u8| same_cdrom(&physical, &dos_device(*c)) && std::fs::metadata(format!("{}:\\", *c as char)).is_ok();
        let found = (b'A'..=b'Z').find(ready);
        if found.is_some() || Instant::now() >= until {
            break found;
        }
        std::thread::sleep(Duration::from_millis(100));
    });
    if drive.is_none() && ours {
        // an .img that isn't a CD image can mount as an unreadable drive: not left behind, holding the file
        _ = DetachVirtualDisk(h, DETACH_VIRTUAL_DISK_FLAG_NONE, 0);
    }
    _ = CloseHandle(h);
    drive
}

// The device behind a drive letter (\Device\CdRom1); "" for a letter not in use.
unsafe fn dos_device(c: u8) -> String {
    let mut buf = [0u16; 260];
    _ = QueryDosDeviceW(&HSTRING::from(format!("{}:", c as char)), Some(&mut buf));
    until_nul(&buf)
}

// Whether a virtual disk's path (\\.\CDROM1) and a drive letter's device (\Device\CdRom1) are the same drive.
fn same_cdrom(physical: &str, device: &str) -> bool {
    let number = |s: &str, head: &str| {
        let n = s.to_ascii_lowercase().strip_prefix(head)?.to_string();
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
    };
    number(physical, r"\\.\cdrom").is_some_and(|n| number(device, r"\device\cdrom") == Some(n))
}

fn image_note(ko: bool, opened: bool, name: &str, c: u8) -> String {
    let (en, k) = if opened {
        ("Opened {name} as {d} · when done, right-click the {d} button > Eject", "{name}를 {d} 로 열었음 · 다 쓰면 {d} 버튼 오른쪽 클릭 > 꺼내기")
    } else {
        ("{name} is mounted as {d}", "{name}가 {d} 에 연결됨")
    };
    (if ko { k } else { en }).replace("{d}", &format!("{}:", c as char)).replace("{name}", name)
}

// WM_IMAGE_DONE: the drive in the pane the image was opened from, if it hasn't gone elsewhere since and nothing is held
// (a menu, a dialog, a rename); else only said.
pub(crate) unsafe fn image_done(main: HWND, lp: LPARAM) {
    if lp.0 == 0 {
        return;
    }
    let d = *Box::from_raw(lp.0 as *mut ImageDone);
    let wait = IMAGE.with_borrow_mut(|w| w.take_if(|w| w.path == d.path));
    let name = base_of(&d.path);
    if wait.is_some() && app(|a| a.note.as_ref().is_some_and(|n| n.0 == opening_note()) && a.note.take().is_some()) {
        update_status();
    }
    let Some(c) = d.drive else {
        if !d.opened {
            fail(Fail::AddrCantOpen, name);
        }
        return;
    };
    IMAGE_DRIVES.fetch_or(1 << (c - b'A'), Ordering::Relaxed);
    _ = PostMessageW(Some(main), WM_DRIVES, WPARAM(0), LPARAM(0)); // its button, should the device notice not come
    let at = wait.and_then(|w| waiting_pane(w.pane)).filter(|_| !net_held(main));
    let at = at.filter(|&i| navigate(i, &format!("{}:\\", c as char)));
    set_note(image_note(KO.load(Ordering::Relaxed), at.is_some(), name, c));
    if let Some(i) = at.filter(|&i| app(|a| a.s.active == i && a.main == GetForegroundWindow())) {
        focus_view(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letter_of_the_mounted_image() {
        assert!(same_cdrom(r"\\.\CDROM1", r"\Device\CdRom1") && same_cdrom(r"\\.\cdrom10", r"\DEVICE\CDROM10"));
        for (p, d) in [
            (r"\\.\CDROM1", r"\Device\CdRom10"),
            (r"\\.\CDROM10", r"\Device\CdRom1"),
            (r"\\.\CDROM1", r"\Device\HarddiskVolume1"),
            (r"\\.\PhysicalDrive1", r"\Device\CdRom1"),
            (r"\\.\CDROM", r"\Device\CdRom"),
            (r"\\.\CDROM1", ""),
            ("", ""),
        ] {
            assert!(!same_cdrom(p, d), "{p} {d}");
        }
    }

    #[test]
    fn images_windows_mounts() {
        assert!(image_ext(r"C:\d\setup.ISO") && image_ext(r"C:\d\disk.img"));
        assert!(!image_ext(r"C:\d\disk.vhdx") && !image_ext(r"C:\d.iso\a.zip"));
        assert!(windows_progid("Windows.IsoFile") && windows_progid("windows.isofile"));
        assert!(!windows_progid("Bandizip.iso") && !windows_progid("Windows.VhdFile") && !windows_progid(""));
    }

    #[test]
    fn downloaded_images_ask() {
        let mark = |s: &str| Ok(Some(s.as_bytes().to_vec()));
        assert!(from_internet(mark("[ZoneTransfer]\r\nZoneId=3\r\n")) && from_internet(mark("ZoneId=4")));
        assert!(from_internet(mark("?")) && from_internet(Err(std::io::ErrorKind::PermissionDenied.into())));
        assert!(!from_internet(Ok(None)) && !from_internet(mark("ZoneId=1")));
    }

    #[test]
    fn image_notes() {
        assert_eq!(image_note(true, true, "설치.iso", b'E'), "설치.iso를 E: 로 열었음 · 다 쓰면 E: 버튼 오른쪽 클릭 > 꺼내기");
        assert_eq!(image_note(true, false, "설치.iso", b'E'), "설치.iso가 E: 에 연결됨");
        assert_eq!(image_note(false, true, "setup.iso", b'E'), "Opened setup.iso as E: · when done, right-click the E: button > Eject");
        assert_eq!(image_note(false, false, "{d}.iso", b'E'), "{d}.iso is mounted as E:");
    }
}
