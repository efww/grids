use crate::*;
use windows::Win32::Media::Speech::*;

// ---------- Ctrl+R in the preview: its text read aloud by Windows' own voice ----------

pub(crate) const WM_SPEAK_DONE: u32 = WM_APP + 89; // to the preview: a reading ended by itself, wParam = RUN then; why stays in NOTE

// Odd while a reading goes on, even while quiet. It moves on every start, stop and end, so the worker of an older
// number stops, and an older end's message is dropped.
static RUN: AtomicUsize = AtomicUsize::new(0);
static NOTE: Mutex<Option<String>> = Mutex::new(None); // why the last reading failed

pub(crate) enum Say {
    Words(Vec<u16>),
    File(String), // a document whose words aren't on screen as text: read by doc_text on the worker
}

/// Whether there is something to read aloud, without building it: the header's button asks on every paint.
pub(crate) fn can_say(body: &Body, path: &str) -> bool {
    has_text(body) || matches!(body, Body::Pages { .. } | Body::Handler(_)) && has_doc_text(path)
}

pub(crate) fn what_to_say(body: &Body, path: &str, ko: bool) -> Option<Say> {
    if !can_say(body, path) {
        return None;
    }
    let words = |ko| read_text(body, ko).map(|t| t.encode_utf16().collect::<Vec<_>>());
    // "only the first part" in Korean must not ask for a Korean voice under an English text
    Some(match words(false) {
        Some(w) if ko && has_hangul(&w) => Say::Words(words(true)?),
        Some(w) => Say::Words(w),
        None => Say::File(path.into()),
    })
}

/// Of Tab's box: the selection, or from the caret on. UTF-16 units, as the edit counts them.
pub(crate) fn said_part(text: &[u16], from: usize, to: usize) -> &[u16] {
    let end = if from < to { to.min(text.len()) } else { text.len() };
    &text[from.min(end)..end]
}

fn has_hangul(text: &[u16]) -> bool {
    text.iter().any(|c| matches!(c, 0xAC00..=0xD7A3 | 0x1100..=0x11FF | 0x3131..=0x318E))
}

pub(crate) fn speaking() -> bool {
    RUN.load(Ordering::Relaxed) & 1 == 1
}

fn stopped(run: usize) -> usize {
    (run | 1) + 1
}

/// Whether one was going on. The voice falls silent within about 100 ms.
pub(crate) fn speak_stop() -> bool {
    RUN.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |r| Some(stopped(r))).is_ok_and(|r| r & 1 == 1)
}

/// The note of the reading that ended at `run`; None: it went well, or was left since.
pub(crate) fn speak_note(run: usize) -> Option<String> {
    let mut note = NOTE.lock().unwrap_or_else(|e| e.into_inner());
    if RUN.load(Ordering::Relaxed) == run { note.take() } else { None }
}

// From the UI thread, after speak_stop. Loading a voice can take seconds: never on that thread.
pub(crate) fn speak(h: HWND, say: Say) {
    let run = RUN.fetch_add(1, Ordering::Relaxed) + 1;
    let hwnd = h.0 as isize;
    let end = move |r: std::result::Result<(), String>| {
        let mut note = NOTE.lock().unwrap_or_else(|e| e.into_inner());
        if RUN.compare_exchange(run, run + 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            *note = r.err();
            unsafe { _ = PostMessageW(Some(HWND(hwnd as _)), WM_SPEAK_DONE, WPARAM(run + 1), LPARAM(0)) };
        }
    };
    let job = std::thread::Builder::new().name("grids-speak".into()).spawn(move || unsafe {
        // multithreaded: this thread pumps no messages, which a voice in an apartment of its own would wait for
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        // a document the parser trips on must not leave the button at "stop"
        end(std::panic::catch_unwind(|| read_aloud(run, say)).unwrap_or_else(|_| Err(failed())));
        if com {
            CoUninitialize();
        }
    });
    if job.is_err() {
        end(Err(failed()));
    }
}

fn failed() -> String {
    tr("Couldn't read aloud: check the sound output and Windows' voices", "소리 내어 읽지 못함: 소리 출력 장치와 Windows 음성을 확인하세요").into()
}

unsafe fn read_aloud(run: usize, say: Say) -> std::result::Result<(), String> {
    let mut words = match say {
        Say::Words(w) => w,
        Say::File(p) => doc_text(&p).map_err(|why| format!("{}: {why}", tr("Couldn't read aloud", "소리 내어 읽지 못함")))?.0.encode_utf16().collect(),
    };
    if String::from_utf16_lossy(&words).trim().is_empty() {
        return Err(tr("No text to read here", "여기에는 읽을 글이 없음").into());
    }
    words.iter_mut().filter(|c| **c == 0).for_each(|c| *c = 32);
    words.push(0);
    let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).map_err(|_| failed())?;
    if has_hangul(&words) {
        let ko = korean_voice().ok_or(tr(
            "No Korean voice: add one in Windows Settings > Time & language > Speech",
            "한국어 음성이 없음: Windows 설정 > 시간 및 언어 > 음성에서 한국어 음성을 추가하세요",
        ))?;
        voice.SetVoice(&ko).map_err(|_| failed())?;
    }
    if RUN.load(Ordering::Relaxed) != run {
        return Ok(()); // stopped while the document was read or the voice loaded
    }
    let mut stream = 0;
    voice.Speak(PCWSTR(words.as_ptr()), (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32, Some(&mut stream)).map_err(|_| failed())?;
    while RUN.load(Ordering::Relaxed) == run {
        let mut st = SPVOICESTATUS::default();
        voice.GetStatus(&mut st, std::ptr::null_mut()).map_err(|_| failed())?;
        if st.hrLastResult.is_err() {
            return Err(failed());
        }
        // both: before its turn comes the voice may still say "done"
        if st.dwRunningState & SPRS_DONE.0 as u32 != 0 && st.ulCurrentStream == stream {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    _ = voice.Speak(PCWSTR::null(), (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32, None);
    Ok(())
}

// The second place: voices added in Windows Settings may be listed only there.
unsafe fn korean_voice() -> Option<ISpObjectToken> {
    [SPCAT_VOICES, w!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Speech_OneCore\\Voices")].into_iter().find_map(|place| {
        let cat: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
        cat.SetId(place, false).ok()?;
        let mut token = None;
        cat.EnumTokens(w!("Language=412"), PCWSTR::null()).ok()?.Next(1, &mut token, None).ok()?;
        token
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn speak_language() {
        for ko in ["안녕", "Report 보고서", "ㅋㅋ", "\u{1112}\u{1161}"] {
            assert!(has_hangul(&w(ko)), "{ko}");
        }
        for other in ["", "Hello, 123", "日本語 かな", "😀"] {
            assert!(!has_hangul(&w(other)), "{other}");
        }
    }

    #[test]
    fn speak_picks_text() {
        let text = |t: &str, cut| Body::Text { text: t.into(), kind: TextKind::Plain, cut };
        let words = |b: &Body, ko| match what_to_say(b, "a.txt", ko) {
            Some(Say::Words(t)) => String::from_utf16(&t).unwrap(),
            _ => panic!("no words"),
        };
        assert_eq!(words(&text("Hi\nthere", false), true), "Hi\r\nthere");
        // the note under a cut text is in the text's language, so it never picks the voice
        assert!(!has_hangul(&w(&words(&text("Hi", true), true))));
        assert!(words(&text("안녕", true), true).ends_with("앞부분만"));
        // pages and preview handlers: the document's own text, where doc_text reads its type
        let pages = || Body::Pages { pages: Vec::new(), total: 1, all: 1 };
        assert!(matches!(what_to_say(&pages(), "a.hwp", true), Some(Say::File(p)) if p == "a.hwp"));
        assert!(matches!(what_to_say(&Body::Handler(GUID::zeroed()), "a.docx", true), Some(Say::File(_))));
        let pic = Body::Pic(Pix { w: 1, h: 1, bgra: vec![0; 4] });
        for (b, path) in [(pages(), "a.pdf"), (Body::Handler(GUID::zeroed()), "a.xlsx"), (pic, "a.svg"), (text("", false), "a.txt")] {
            assert!(!can_say(&b, path) && what_to_say(&b, path, true).is_none(), "{path}");
        }
    }

    #[test]
    fn speak_from_caret() {
        let t = w("가😀나 end"); // 😀 is two units
        let part = |a, b| String::from_utf16(said_part(&t, a, b)).unwrap();
        assert_eq!([part(0, 0), part(1, 1), part(3, 3)], ["가😀나 end", "😀나 end", "나 end"]);
        assert_eq!([part(0, 1), part(1, 3), part(3, 99)], ["가", "😀", "나 end"]);
        assert_eq!([part(t.len(), t.len()), part(99, 99)], ["", ""]);
    }

    #[test]
    fn speak_run_numbers() {
        // always quiet after a stop, and never the number an end's message still on its way carries
        assert_eq!([stopped(0), stopped(1), stopped(2)], [2, 2, 4]);
    }
}
