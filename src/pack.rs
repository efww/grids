use crate::*;
use miniz_oxide::deflate::core::{compress_to_output, create_comp_flags_from_zip_params, CompressorOxide, TDEFLFlush, TDEFLStatus};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::MetadataExt;

// ---------- Alt+F5 / ⇄ menu: the selected files and folders into one named ZIP ----------
// Unpack's other half (unpack.rs). Explorer's "Compress to > ZIP file" is two menus deep and always lands beside the
// items; this is Total Commander's Alt+F5, 7-Zip's 'Add to "name.zip"', Bandizip's "Compress here": one key, one ZIP
// named after the selection, here or in another pane's folder (a USB stick, a share). Written by Grids itself
// (miniz_oxide deflate, in pieces shared among the CPU's cores) on a worker in its disk's turn; never over an existing file.

pub(crate) const ID_PACK_TO: usize = 951; // ⇄ menu: + pane index (951–966; 950 is ID_SKEL_CHOOSE)
// set on the way out: the ZIP being written stops and is removed
pub(crate) static PACK_STOP: AtomicBool = AtomicBool::new(false);
// the finished ZIP to select: (pane, its folder, name), handed to pick_later on the UI thread (copy_done_msg)
pub(crate) static PACK_PICK: Mutex<Option<(usize, String, String)>> = Mutex::new(None);
// already compressed: stored as they are, deflating them only costs time
const STORED_EXT: [&str; 22] =
    ["jpg", "jpeg", "png", "gif", "heic", "webp", "mp4", "mkv", "mov", "avi", "mp3", "m4a", "aac", "flac", "zip", "7z", "rar", "gz", "bz2", "xz", "zst", "docx"];

pub(crate) fn is_pack_pick(p: usize) -> bool {
    (ID_PACK_TO..ID_PACK_TO + MAXP).contains(&p)
}

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
}
static CRC: [u32; 256] = crc_table();

// CRC-32 (ZIP's), carried on from `crc` (0 to start)
fn crc32(crc: u32, data: &[u8]) -> u32 {
    !data.iter().fold(!crc, |c, &b| CRC[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

fn stored_kind(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| STORED_EXT.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

// A FILETIME as MS-DOS (time, date), local; before 1980 (or unknown) as 1980-01-01 00:00, after 2107 as 2107.
fn dos_time(ft: u64) -> (u16, u16) {
    let d = local_date(ft);
    if d[0] < 1980 {
        return (0, 1 << 5 | 1);
    }
    (d[3] << 11 | d[4] << 5 | d[5] / 2, (d[0].min(2107) - 1980) << 9 | d[1] << 5 | d[2])
}

// The ZIP's name before ".zip": one folder by its whole name ("v1.2", not "v1"), otherwise as Ctrl+F7's new folder.
fn pack_base(names: &[&str], one_dir: bool, fallback: &str) -> String {
    match names {
        [one] if one_dir => group_base(&[format!("{one}.x").as_str()], fallback), // ".x": the part group_base cuts
        _ => group_base(names, fallback),
    }
}

// An item's name in the ZIP: a drive picked in This PC is "D:", which would make Path::join drop the target folder
fn item_name(p: &str) -> String {
    short_name(p).replace(':', "")
}

// "name.zip", then "name (2).zip" …
fn zip_names(base: &str) -> impl Iterator<Item = String> + '_ {
    (1..=999).map(move |k| group_name(base, k) + ".zip")
}

struct Item {
    name: String, // in the ZIP: '/' between parts, a folder ends in '/'
    path: String,
    dir: bool,
    size: u64,
    ft: u64,
}

#[derive(Debug)]
enum PackFail {
    Big,  // shortcut: no ZIP64, so 4 GB a file / in all; ZIP64 if people pack more than that
    Many, // over 65,535 entries (no ZIP64 either)
    Stop,
    Io(std::io::Error, String),
}

fn at(e: std::io::Error, path: &str) -> PackFail {
    if e.kind() == std::io::ErrorKind::Interrupted { PackFail::Stop } else { PackFail::Io(e, path.to_string()) }
}

#[derive(Default)]
struct Packed {
    name: String, // the ZIP made; empty: nothing to pack
    items: usize, // picked
    bytes: u64,   // files' sizes
    zip: u64,     // the ZIP's
    links: usize, // junctions and symbolic links, skipped
    online: usize,
    numbered: usize, // same name as another picked item: " (2)" … added in the ZIP
    left: usize,     // files another app holds or not allowed to be read, folders that can't be opened (1 each): left out
    first_left: String, // the first one's name; a folder's ends in '\'
}

impl Packed {
    fn leave(&mut self, n: usize, first: String) {
        if self.left == 0 {
            self.first_left = first;
        }
        self.left += n;
    }
}

// Held by another app or not allowed to be read: left out of the ZIP. Any other error (a drive gone) stops it.
fn unreadable(e: &std::io::Error) -> bool {
    [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].iter().any(|c| e.raw_os_error() == Some(c.0 as i32))
}

// At the top of a drive or share, what nobody put there: deleted files (not to be handed on) and Windows' restore data.
fn drive_own(dir: &str, kid: &str) -> bool {
    Path::new(dir).parent().is_none() && ["$RECYCLE.BIN", "System Volume Information"].iter().any(|n| n.eq_ignore_ascii_case(kid))
}

// One picked item and everything under it, folders first; links and online-only cloud files are counted, not read, and
// so is a folder that can't be opened.
fn walk(path: &str, name: String, out: &mut Vec<Item>, c: &mut Packed) -> std::result::Result<(), PackFail> {
    if PACK_STOP.load(Ordering::Relaxed) {
        return Err(PackFail::Stop);
    }
    let m = match std::fs::symlink_metadata(path) {
        Err(e) if unreadable(&e) => {
            c.leave(1, short_name(path));
            return Ok(());
        }
        m => m.map_err(|e| at(e, path))?,
    };
    if m.file_type().is_symlink() {
        c.links += 1; // a junction too (a name-surrogate reparse point); OneDrive's own files are not
        return Ok(());
    }
    if !m.is_dir() {
        if m.file_attributes() & ONLINE_ONLY != 0 {
            c.online += 1;
        } else {
            out.push(Item { name, path: path.to_string(), dir: false, size: m.len(), ft: m.last_write_time() });
        }
        return Ok(());
    }
    let list = match std::fs::read_dir(path) {
        Err(e) if unreadable(&e) => {
            c.leave(1, short_name(path) + "\\");
            return Ok(());
        }
        d => d.map_err(|e| at(e, path))?,
    };
    // a listing cut short (a share or USB stick gone) is an error, not a ZIP with files missing
    let kids: std::io::Result<Vec<String>> = list.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect();
    let mut kids = kids.map_err(|e| at(e, path))?;
    kids.retain(|k| !drive_own(path, k));
    kids.sort_by_key(|k| k.to_lowercase());
    out.push(Item { name: format!("{name}/"), path: path.to_string(), dir: true, size: 0, ft: m.last_write_time() });
    for k in kids {
        walk(&format!("{}\\{k}", path.trim_end_matches('\\')), format!("{name}/{k}"), out, c)?;
    }
    Ok(())
}

// Items picked from several folders (search results, a library) can share a name, which would overwrite each other when
// unpacked: the first keeps it, the next get "cover (2).jpg", a folder "Photos (2)", past every name in use (files and
// folders together, any case). `tops`: where each picked item starts in `items`. Returns how many got a number.
fn number_same(items: &mut [Item], tops: &[usize]) -> usize {
    let top = |t: &Item| t.name.trim_end_matches('/').to_string();
    let mut used: HashSet<String> = tops.iter().map(|&k| top(&items[k]).to_lowercase()).collect();
    let mut next: HashMap<String, u32> = HashMap::new(); // a name seen: the number to try next
    let mut numbered = 0;
    for (j, &from) in tops.iter().enumerate() {
        let old = top(&items[from]);
        let Some(k) = next.get_mut(&old.to_lowercase()) else {
            next.insert(old.to_lowercase(), 2);
            continue;
        };
        let (stem, ext) = crate::rename_rules::split_ext(&old, items[from].dir);
        let new = loop {
            let name = group_name(stem, *k) + ext;
            *k += 1;
            if used.insert(name.to_lowercase()) {
                break name;
            }
        };
        let end = tops.get(j + 1).copied().unwrap_or(items.len());
        for t in &mut items[from..end] {
            t.name.replace_range(..old.len(), &new);
        }
        numbered += 1;
    }
    numbered
}

// Checked before anything is written.
fn pack_limit(items: &[Item]) -> std::result::Result<(), PackFail> {
    if items.len() > 0xFFFF {
        return Err(PackFail::Many);
    }
    match items.iter().map(|t| t.size).sum::<u64>() {
        n if n >= 0xFFFF_FFFF => Err(PackFail::Big),
        _ => Ok(()),
    }
}

fn le(h: &mut Vec<u8>, v: &[u32], w16: bool) {
    for x in v {
        if w16 { h.extend((*x as u16).to_le_bytes()) } else { h.extend(x.to_le_bytes()) }
    }
}

// Files are deflated in pieces of this size, each on its own, so several cores can work on one batch (as pigz does).
const PIECE: usize = 1 << 20;
const BATCH: usize = 16 * PIECE; // read ahead at most
const BATCH_PIECES: usize = 256;

// A piece of items[item]: its bytes, and whether the file ends with it. A folder is one empty piece.
struct Piece {
    item: usize,
    data: Vec<u8>,
    last: bool,
}

// One piece raw-deflated. Sync ends a piece on a byte boundary with no end mark, so a file's pieces put one after
// another are one deflate stream; Finish closes it.
fn deflate(c: &mut CompressorOxide, p: &Piece) -> std::io::Result<Vec<u8>> {
    if PACK_STOP.load(Ordering::Relaxed) {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    c.reset();
    let mut out = Vec::new();
    let (flush, want) = if p.last { (TDEFLFlush::Finish, TDEFLStatus::Done) } else { (TDEFLFlush::Sync, TDEFLStatus::Okay) };
    let (st, used) = compress_to_output(c, &p.data, flush, |b| {
        out.extend_from_slice(b);
        true
    });
    if st == want && used == p.data.len() { Ok(out) } else { Err(std::io::Error::other("deflate")) }
}

// Every piece deflated, in their order, by up to `workers` threads, this one among them; `comps` are kept for the next
// batch. A helper that can't start leaves its share to the others.
fn deflate_all(pieces: &[Piece], items: &[Item], comps: &mut Vec<CompressorOxide>, workers: usize) -> Vec<std::io::Result<Vec<u8>>> {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let n = pieces.iter().filter(|p| !items[p.item].dir).count().clamp(1, workers.max(1));
    while comps.len() < n {
        comps.push(CompressorOxide::new(create_comp_flags_from_zip_params(6, -15, 0))); // -15: raw deflate, no zlib header
    }
    let out: Vec<OnceLock<std::io::Result<Vec<u8>>>> = pieces.iter().map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    let work = |c: &mut CompressorOxide| loop {
        let k = next.fetch_add(1, Ordering::Relaxed);
        let Some(p) = pieces.get(k) else { break };
        _ = out[k].set(if items[p.item].dir { Ok(Vec::new()) } else { deflate(c, p) });
    };
    let work = &work;
    let (own, helpers) = comps[..n].split_at_mut(1);
    std::thread::scope(|s| {
        for c in helpers {
            _ = std::thread::Builder::new().name("grids-pack".into()).spawn_scoped(s, move || {
                // caught here: scope would pass a helper's panic on; its piece is missing below, an error
                _ = catch_unwind(AssertUnwindSafe(|| {
                    _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) }; // the window first
                    work(c)
                }));
            });
        }
        work(&mut own[0]);
    });
    out.into_iter().map(|o| o.into_inner().unwrap_or_else(|| Err(std::io::Error::other("deflate")))).collect()
}

fn pack_method(it: &Item) -> u32 {
    if it.dir || stored_kind(&it.name) { 0 } else { 8 }
}

// The ZIP being written: the central directory so far and its entries, where the entry being written starts, and what
// went into it.
struct ZipOut<'a, W> {
    w: &'a mut W,
    cd: Vec<u8>,
    n: u32,
    off: u64,
    crc: u32,
    size: u64,
    csize: u64,
}

impl<W: Write + Seek> ZipOut<'_, W> {
    // An entry's local header, its CRC and sizes left 0 until end().
    fn begin(&mut self, it: &Item) -> std::result::Result<(), PackFail> {
        let (time, date) = dos_time(it.ft);
        let mut h = 0x0403_4b50u32.to_le_bytes().to_vec();
        le(&mut h, &[20, 0x800, pack_method(it), time as u32, date as u32], true);
        le(&mut h, &[0, 0, 0], false);
        le(&mut h, &[it.name.len() as u32, 0], true);
        h.extend(it.name.as_bytes());
        (self.crc, self.size, self.csize) = (0, 0, 0);
        self.w.write_all(&h).map_err(|e| at(e, &it.name))
    }

    // More of the entry: `raw` as read, `packed` as it goes into the ZIP.
    fn data(&mut self, it: &Item, raw: &[u8], packed: &[u8]) -> std::result::Result<(), PackFail> {
        if PACK_STOP.load(Ordering::Relaxed) {
            return Err(PackFail::Stop);
        }
        self.crc = crc32(self.crc, raw);
        self.size += raw.len() as u64;
        self.csize += packed.len() as u64;
        self.w.write_all(packed).map_err(|e| at(e, &it.path))
    }

    // The entry is whole: its local header filled in, its line in the central directory.
    fn end(&mut self, it: &Item) -> std::result::Result<(), PackFail> {
        // a file that grew while it was read
        if [self.off, self.size, self.csize].iter().any(|&v| v > 0xFFFF_FFFF) {
            return Err(PackFail::Big);
        }
        let mut sums = vec![];
        le(&mut sums, &[self.crc, self.csize as u32, self.size as u32], false);
        if !it.dir {
            let w = &mut *self.w;
            w.seek(SeekFrom::Start(self.off + 14)).and_then(|_| w.write_all(&sums)).and_then(|_| w.seek(SeekFrom::End(0))).map_err(|e| at(e, &it.name))?;
        }
        let (time, date) = dos_time(it.ft);
        let cd = &mut self.cd;
        cd.extend(0x0201_4b50u32.to_le_bytes());
        le(cd, &[20, 20, 0x800, pack_method(it), time as u32, date as u32], true);
        cd.extend(sums);
        le(cd, &[it.name.len() as u32, 0, 0, 0, 0], true);
        le(cd, &[if it.dir { 0x10 } else { 0x20 }, self.off as u32], false); // MS-DOS attributes: folder / archive
        cd.extend(it.name.as_bytes());
        self.n += 1;
        self.off += 30 + it.name.len() as u64 + self.csize;
        Ok(())
    }

    // The batch deflated, then written in its order; `open`: the last file's entry is begun and not over yet.
    fn flush(&mut self, batch: &mut Vec<Piece>, open: &mut bool, items: &[Item], comps: &mut Vec<CompressorOxide>, workers: usize) -> std::result::Result<(), PackFail> {
        let packed = deflate_all(batch, items, comps, workers);
        for (p, z) in batch.drain(..).zip(packed) {
            let it = &items[p.item];
            if !*open {
                self.begin(it)?;
            }
            self.data(it, &p.data, &z.map_err(|e| at(e, &it.path))?)?;
            if p.last {
                self.end(it)?;
            }
            *open = !p.last;
        }
        Ok(())
    }
}

// The ZIP: each entry's local header, its data, then the header filled in (no data descriptor), the central
// directory and its end. UTF-8 names (flag bit 11). Returns the ZIP's size and the items left out (unreadable).
fn pack_write<W: Write + Seek>(w: &mut W, items: &[Item]) -> std::result::Result<(u64, Vec<usize>), PackFail> {
    pack_write_on(w, items, std::thread::available_parallelism().map_or(1, |n| n.get().min(8)))
}

// This thread alone reads and writes, in the list's order; the bytes are the same for any number of `workers`.
fn pack_write_on<W: Write + Seek>(w: &mut W, items: &[Item], workers: usize) -> std::result::Result<(u64, Vec<usize>), PackFail> {
    let mut z = ZipOut { w, cd: Vec::new(), n: 0, off: 0, crc: 0, size: 0, csize: 0 };
    let (mut batch, mut held, mut open, mut comps) = (Vec::new(), 0, false, Vec::new());
    let (mut left, mut first) = (Vec::new(), None);
    for (k, it) in items.iter().enumerate() {
        let io = |e| at(e, &it.path);
        // opened before anything of its entry is written, so a file left out leaves no trace
        let mut f = match (!it.dir).then(|| std::fs::File::open(&it.path)).transpose() {
            Err(e) if unreadable(&e) => {
                first.get_or_insert(io(e));
                left.push(k);
                continue;
            }
            f => f.map_err(io)?,
        };
        if let (Some(f), 0) = (&mut f, pack_method(it)) {
            z.flush(&mut batch, &mut open, items, &mut comps, workers)?;
            held = 0;
            z.begin(it)?;
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = f.read(&mut buf).map_err(io)?;
                z.data(it, &buf[..n], &buf[..n])?;
                if n == 0 {
                    break;
                }
            }
            z.end(it)?;
            continue;
        }
        loop {
            if PACK_STOP.load(Ordering::Relaxed) {
                return Err(PackFail::Stop);
            }
            let mut data = Vec::new();
            if let Some(f) = &mut f {
                data.reserve_exact(it.size.min(PIECE as u64) as usize);
                f.take(PIECE as u64).read_to_end(&mut data).map_err(io)?;
            }
            // short of a whole piece only at the file's end; one that ends on a boundary closes with an empty piece
            let last = data.len() < PIECE;
            held += data.len();
            batch.push(Piece { item: k, data, last });
            if held + PIECE > BATCH || batch.len() >= BATCH_PIECES {
                z.flush(&mut batch, &mut open, items, &mut comps, workers)?;
                held = 0;
            }
            if last {
                break;
            }
        }
    }
    // not one file could be read: no ZIP of empty folders
    if let Some(e) = first.filter(|_| left.len() == items.iter().filter(|t| !t.dir).count()) {
        return Err(e);
    }
    z.flush(&mut batch, &mut open, items, &mut comps, workers)?;
    let ZipOut { w, mut cd, n, off, .. } = z;
    let end = off + cd.len() as u64;
    if end > 0xFFFF_FFFF {
        return Err(PackFail::Big);
    }
    let mut e = 0x0605_4b50u32.to_le_bytes().to_vec();
    le(&mut e, &[0, 0, n, n], true);
    le(&mut e, &[cd.len() as u32, off as u32], false);
    le(&mut e, &[0], true);
    cd.extend(e);
    w.write_all(&cd).map_err(|e| at(e, "ZIP"))?;
    Ok((end + 22, left))
}

// Worker thread: the whole list first (so a ZIP made inside a picked folder never holds itself), the limits, then
// the ZIP under a free name; a ZIP left half-written (an error, Grids closing) is removed. A file or folder that can't
// be opened is left out and told, but for Office's own ~$ lock file, which is nobody's work.
fn pack_job(all: &[String], dst: &str, fallback: &str) -> std::result::Result<Packed, PackFail> {
    let (mut items, mut c) = (Vec::new(), Packed { items: all.len(), ..Default::default() });
    let mut tops = Vec::new();
    for p in all {
        let (from, left) = (items.len(), c.left);
        walk(p, item_name(p), &mut items, &mut c)?;
        if items.len() > from {
            tops.push(from); // a skipped link or online-only file takes no name
        } else if c.left > left {
            c.items -= 1; // the picked folder itself left out
        }
    }
    // something left out and not one file to pack: no ZIP of empty folders that passes for the whole
    if items.is_empty() || (c.left > 0 && items.iter().all(|t| t.dir)) {
        return Ok(c);
    }
    pack_limit(&items)?;
    c.numbered = number_same(&mut items, &tops);
    let names: Vec<String> = all.iter().map(|p| item_name(p)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let base = pack_base(&names, all.len() == 1 && items[0].dir, fallback);
    let made = zip_names(&base).find_map(|n| {
        match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(Path::new(dst).join(&n)) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            r => Some(r.map(|f| (n, f))),
        }
    });
    let (name, f) = made.unwrap_or_else(|| Err(std::io::ErrorKind::AlreadyExists.into())).map_err(|e| at(e, dst))?;
    let path = Path::new(dst).join(&name).to_string_lossy().into_owned();
    let mut w = std::io::BufWriter::with_capacity(1 << 18, f);
    let res = pack_write(&mut w, &items).and_then(|n| w.flush().map(|_| n).map_err(|e| at(e, &path)));
    drop(w);
    let wide = HSTRING::from(path.as_str());
    match res {
        Ok((zip, left)) => {
            unsafe { SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(wide.as_ptr() as _), None) };
            c.bytes = items.iter().map(|t| t.size).sum::<u64>() - left.iter().map(|&k| items[k].size).sum::<u64>();
            c.items -= left.iter().filter(|k| tops.binary_search(k).is_ok()).count();
            let mut told = left.iter().map(|&k| (short_name(&items[k].path), items[k].size)).filter(|(n, size)| junk_kind(n, *size, || false) != Some(3));
            if let Some((n, _)) = told.next() {
                c.leave(1 + told.count(), n); // on top of what walk left out
            }
            (c.name, c.zip) = (name, zip);
            Ok(c)
        }
        Err(e) => {
            _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

// The status line's words when it is over; (text, warn).
fn pack_text(ko: bool, c: &Packed) -> (String, bool) {
    let n = c.items;
    let mut s = match (ko, c.name.is_empty()) {
        (true, true) => "ZIP으로 묶을 것이 없음".to_string(),
        (false, true) => "Nothing to pack".to_string(),
        (true, false) => format!("{n}개를 ZIP으로 묶었습니다 → {} ({} → {})", mid_cut(&c.name, 40), human(c.bytes), human(c.zip)),
        (false, false) => format!("Packed {n} {} into a ZIP → {} ({} → {})", if n == 1 { "item" } else { "items" }, mid_cut(&c.name, 40), human(c.bytes), human(c.zip)),
    };
    if c.left > 0 {
        let (k, more, name) = (c.left, c.left - 1, mid_cut(&c.first_left, 30));
        s += &if ko { format!(" · 못 읽은 {k}개 빠짐: {name}") } else { format!(" · {k} unreadable left out: {name}") };
        if more > 0 {
            s += &if ko { format!(" 외 {more}개") } else { format!(" and {more} more") };
        }
    }
    for (k, en, kr) in [
        (c.numbered, "{k} with the same name numbered", "이름이 겹친 {k}개는 번호를 붙임"),
        (c.links, "{k} links skipped", "링크 {k}개 건너뜀"),
        (c.online, "{k} online-only skipped", "온라인 전용 {k}개 건너뜀"),
    ] {
        if k > 0 {
            s += " · ";
            s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
        }
    }
    (s, c.name.is_empty() || c.links + c.online + c.left > 0)
}

fn pack_fail_text(ko: bool, f: &PackFail) -> String {
    match (f, ko) {
        (PackFail::Big, false) => "Not packed: over 4 GB, too big for this ZIP · use 7-Zip".into(),
        (PackFail::Big, true) => "묶지 않음: 4GB가 넘어 이 ZIP에 담을 수 없음 · 7-Zip을 쓰세요".into(),
        (PackFail::Many, false) => "Not packed: over 65,535 files and folders · use 7-Zip".into(),
        (PackFail::Many, true) => "묶지 않음: 파일·폴더가 65,535개를 넘음 · 7-Zip을 쓰세요".into(),
        (PackFail::Io(e, p), false) => format!("Packing stopped at {}: {e}", short_name(p)),
        (PackFail::Io(e, p), true) => format!("ZIP 묶기 멈춤 ({}): {e}", short_name(p)),
        (PackFail::Stop, _) => String::new(),
    }
}

// Alt+F5 in a file list: the pane's whole selection into a ZIP in its own folder.
pub(crate) unsafe fn pack_key(i: usize) {
    let picked = pane_picked(i);
    let dir = app(|a| a.s.paths[i].clone());
    pack_start(i, dir, picked);
}

// The ⇄ menu's entry: here, then the other panes' folders (grey where a ZIP can't be made).
pub(crate) unsafe fn pack_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let ok = picked.is_ok();
    let here = app(|a| a.s.paths[src].clone());
    let flags = |dst: &str| if ok && is_fs(dst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(sub, flags(&here), ID_PACK_TO + src, &HSTRING::from(tr2(M_PACK_HERE)));
    if !others.is_empty() {
        _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (k, label, path) in others {
        _ = AppendMenuW(sub, flags(path), ID_PACK_TO + k, label);
    }
    _ = AppendMenuW(menu, if ok { MF_POPUP } else { MF_POPUP | MF_GRAYED }, sub.0 as usize, &HSTRING::from(tr2(M_PACK)));
}

// Picked from the ⇄ menu: pane `k`'s folder as the menu showed it (the menu's own pane: here).
pub(crate) unsafe fn pack_pick(src: usize, k: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let now = app(|a| a.s.paths.get(k).cloned().unwrap_or_default());
    if k != src && !others.iter().any(|(i, _, shown)| *i == k && *shown == now) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    pack_start(src, now, picked);
}

unsafe fn say(text: &str) {
    _ = MessageBeep(MB_ICONWARNING);
    set_note(text.to_string());
}

// Checks on the UI thread, then the work on a worker in its turn for `dst`'s disk (as a copy's).
unsafe fn pack_start(i: usize, dst: String, picked: std::result::Result<Vec<String>, Pick>) {
    let all = match picked {
        _ if stale(i) => return say(tr("Can't pack here yet · the folder is still opening", "아직 ZIP으로 묶을 수 없음 · 폴더를 여는 중")),
        Ok(p) => p,
        Err(Pick::Empty) => return say(tr("Select the files or folders to pack into a ZIP first", "ZIP으로 묶을 파일·폴더를 먼저 고르세요")),
        Err(Pick::TooMany) => return say(tr("Too many items selected to pack (over 10,000)", "ZIP으로 묶을 항목이 너무 많음 (1만 개 초과)")),
        Err(Pick::Unreadable) => return say(tr("Only items in a folder on disk can be packed", "디스크 폴더에 있는 항목만 ZIP으로 묶을 수 있음")),
    };
    if !is_fs(&dst) {
        return say(tr("A ZIP can be made only in a folder on disk", "ZIP은 디스크 폴더에만 만들 수 있음"));
    }
    let (main, ko) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed));
    let here = app(|a| a.s.paths[i] == dst);
    let fallback = tr("Archive", "압축 파일").to_string();
    let busy = Busy::new();
    let turn = queue_key(&all, &dst, false).map(|k| Turn::take(k, turn_label(ko, ("Pack {n} into a ZIP", "ZIP으로 묶기 {n}"), all.len(), &dst)));
    let waits = turn_waits(turn.as_ref());
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let (res, start) = {
            let _run = CopyRun::new();
            let _turn = turn;
            let go = _turn.as_ref().is_none_or(Turn::wait);
            let start = Instant::now();
            (if go { pack_job(&all, &dst, &fallback) } else { Err(PackFail::Stop) }, start)
        };
        let (text, warn) = match res {
            Err(PackFail::Stop) => return off_drop(),
            Err(f) => (pack_fail_text(ko, &f), true),
            Ok(c) => {
                if here && !c.name.is_empty() {
                    *PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()) = Some((i, dst.clone(), c.name.clone()));
                }
                pack_text(ko, &c)
            }
        };
        // said as an unpack's is (paste.rs copy_done_msg)
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
        _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => return say(tr("Couldn't start packing", "ZIP 묶기를 시작하지 못함")),
    }
    if waits > 0 {
        set_note(wait_text(waits));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_and_names() {
        assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926); // carried on piece by piece
        assert!(stored_kind("a/IMG_1.JPG") && stored_kind("x.zip") && !stored_kind("a.txt") && !stored_kind("jpg"));
        // one folder whole, one file without its extension, several by what they share
        assert_eq!(pack_base(&["v1.2"], true, "Archive"), "v1.2");
        assert_eq!(pack_base(&["사진.jpg"], false, "Archive"), "사진");
        assert_eq!(pack_base(&["Report 1.docx", "Report 2.docx"], false, "Archive"), "Report");
        assert_eq!(pack_base(&["a.txt", "b.txt"], false, "Archive"), "Archive");
        assert_eq!(pack_base(&["con"], true, "Archive"), "Archive");
        assert_eq!(item_name("D:\\"), "D");
        for (dir, kid, own) in [
            ("D:\\", "$RECYCLE.BIN", true),
            ("D:\\", "$Recycle.Bin", true),
            ("D:", "system volume information", true),
            (r"\\nas\share", "$RECYCLE.BIN", true),
            ("D:\\", "$RECYCLE.BINS", false),
            ("D:\\", "Photos", false),
            (r"D:\old disk", "$RECYCLE.BIN", false),
            (r"\\nas\share\old", "System Volume Information", false),
        ] {
            assert_eq!(drive_own(dir, kid), own, "{dir} {kid}");
        }
        let z: Vec<String> = zip_names("사진").take(3).collect();
        assert_eq!(z, ["사진.zip", "사진 (2).zip", "사진 (3).zip"]);
        assert!(is_pack_pick(ID_PACK_TO) && is_pack_pick(ID_PACK_TO + MAXP - 1) && !is_pack_pick(ID_PACK_TO + MAXP) && !is_pack_pick(ID_PACK_TO - 1));
    }

    #[test]
    fn limits() {
        let it = |size| Item { name: "a".into(), path: String::new(), dir: false, size, ft: 0 };
        assert!(pack_limit(&[it(0xFFFF_FFFE)]).is_ok());
        assert!(matches!(pack_limit(&[it(0xFFFF_FFFF)]), Err(PackFail::Big)));
        assert!(matches!(pack_limit(&[it(1 << 31), it(1 << 31)]), Err(PackFail::Big)));
        assert!(pack_limit(&(0..0xFFFF).map(|_| it(1)).collect::<Vec<_>>()).is_ok());
        assert!(matches!(pack_limit(&(0..0x10000).map(|_| it(1)).collect::<Vec<_>>()), Err(PackFail::Many)));
        assert_eq!(dos_time(0), (0, 0x21)); // 1601: 1980-01-01
    }

    // `n` bytes of text that deflates well and differs from line to line.
    fn lines(n: usize) -> Vec<u8> {
        let (mut v, mut k) = (Vec::with_capacity(n + 80), 0u64);
        while v.len() < n {
            v.extend(format!("{k:08},가나다,the quick brown fox jumps over the lazy dog,{}\r\n", k * 7919 % 1000).bytes());
            k += 1;
        }
        v.truncate(n);
        v
    }

    // Sizes around a piece's edge, a file longer than a batch, more small files than a batch holds, a stored file and
    // folders between them: each reads back whole, its CRC in both headers, and one thread writes the same bytes as many.
    #[test]
    fn pieces_round_trip() {
        let root = std::env::temp_dir().join(format!("grids_pack_pieces_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("t").join("small")).unwrap();
        let mut files: Vec<(String, usize)> = [0, PIECE - 1, PIECE, PIECE + 1, 2 * PIECE, BATCH + PIECE + 123].iter().map(|&n| (format!("t/{n}.csv"), n)).collect();
        files.push(("t/photo.jpg".into(), 100_000));
        files.extend((0..300).map(|k| (format!("t/small/{k:03}.txt"), k * 37)));
        for (name, n) in &files {
            std::fs::write(root.join(name), lines(*n)).unwrap();
        }
        let mut items = vec![];
        walk(&root.join("t").to_string_lossy(), "t".into(), &mut items, &mut Packed::default()).unwrap();
        let [one, many] = [1, 5].map(|workers| {
            let mut cur = std::io::Cursor::new(Vec::new());
            let done = pack_write_on(&mut cur, &items, workers).unwrap();
            assert_eq!(done, (cur.get_ref().len() as u64, vec![]));
            cur.into_inner()
        });
        _ = std::fs::remove_dir_all(&root);
        assert!(one == many, "{} / {} bytes", one.len(), many.len()); // not assert_eq: megabytes in the log
        let mut r = std::io::Cursor::new(&many);
        let es = zip_entries(&mut r).unwrap();
        assert_eq!(es.iter().map(|e| &e.name).collect::<Vec<_>>(), items.iter().map(|t| &t.name).collect::<Vec<_>>());
        let u32_at = |at: usize| u32::from_le_bytes(many[at..at + 4].try_into().unwrap());
        let mut p = u32_at(many.len() - 6) as usize; // the central directory
        for e in &es {
            let want = files.iter().find(|f| f.0 == e.name).map_or(vec![], |f| lines(f.1));
            assert!(zip_read(&mut r, e, BATCH * 2).unwrap() == want, "{}", e.name);
            let crc = crc32(0, &want);
            assert_eq!((u32_at(u32_at(p + 42) as usize + 14), u32_at(p + 16)), (crc, crc), "{}", e.name);
            p += 46 + e.name.len();
        }
    }

    // Written, then read back by the preview's ZIP reader: names (Korean, subfolders, an empty folder), bytes,
    // stored or deflated, and each CRC in the local (+14) and central (+16) headers.
    #[test]
    fn zip_round_trip() {
        let root = std::env::temp_dir().join(format!("grids_pack_{}", std::process::id()));
        let top = root.join("사진 모음");
        std::fs::create_dir_all(top.join("빈 폴더")).unwrap();
        std::fs::create_dir_all(top.join("sub")).unwrap();
        let text = "가나다 hello ".repeat(5000);
        std::fs::write(top.join("메모.txt"), &text).unwrap();
        std::fs::write(top.join("sub").join("a.jpg"), b"not really a jpeg").unwrap();
        let mut c = Packed::default();
        let mut items = vec![];
        walk(&top.to_string_lossy(), "사진 모음".into(), &mut items, &mut c).unwrap();
        let mut cur = std::io::Cursor::new(Vec::new());
        let done = pack_write(&mut cur, &items).unwrap();
        let z = cur.into_inner();
        assert_eq!(done, (z.len() as u64, vec![]));
        assert!(z.len() < text.len() / 4, "deflated: {}", z.len());
        let mut r = std::io::Cursor::new(z.clone());
        let es = zip_entries(&mut r).unwrap();
        let names: Vec<&str> = es.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["사진 모음/", "사진 모음/sub/", "사진 모음/sub/a.jpg", "사진 모음/메모.txt", "사진 모음/빈 폴더/"]);
        let want: [&[u8]; 5] = [b"", b"", b"not really a jpeg", text.as_bytes(), b""];
        let cd = u32::from_le_bytes(z[z.len() - 6..z.len() - 2].try_into().unwrap()) as usize;
        let mut p = cd;
        for (e, w) in es.iter().zip(want) {
            assert_eq!(zip_read(&mut r, e, 1 << 20).unwrap(), w, "{}", e.name);
            let local = u32::from_le_bytes(z[p + 42..p + 46].try_into().unwrap()) as usize;
            let crc = |at: usize| u32::from_le_bytes(z[at..at + 4].try_into().unwrap());
            assert_eq!((crc(local + 14), crc(p + 16)), (crc32(0, w), crc32(0, w)), "{}", e.name);
            let method = u16::from_le_bytes([z[p + 10], z[p + 11]]);
            assert_eq!(method, if e.name.ends_with(".txt") { 8 } else { 0 }, "{}", e.name);
            p += 46 + u16::from_le_bytes([z[p + 28], z[p + 29]]) as usize;
        }
        _ = std::fs::remove_dir_all(&root);
    }

    // The ⇄ menu's copy of items with no file path (paste.rs), on what a real ZIP holds, read as the menu reads a
    // selection: a phone can't be plugged in here. Into a new empty folder, so nothing asks. (Here for pack_job:
    // Windows checks the CRCs that main.rs' hand-made ZIPs leave out.)
    #[test]
    fn zip_items_copied() {
        let root = std::env::temp_dir().join(format!("grids_zip_items_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(root.join("DCIM")).unwrap();
        std::fs::write(root.join("메모.txt"), "가나다 hello").unwrap();
        std::fs::write(root.join("DCIM").join("a.jpg"), b"not really a jpeg").unwrap();
        let big = lines(3 * PIECE + 5); // several pieces: Windows must read them as one stream
        std::fs::write(root.join("DCIM").join("big.csv"), &big).unwrap();
        let zip = pack_job(&[s(&root.join("메모.txt")), s(&root.join("DCIM"))], &s(&root), "Archive").ok().map(|c| root.join(c.name));
        let (picked, can, copied) = unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let zip: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(s(&zip.unwrap())), None).unwrap();
            let list: IEnumShellItems = zip.BindToHandler(None, &BHID_EnumItems).unwrap();
            let mut kids = Vec::new();
            loop {
                let (mut one, mut n) = ([None], 0u32);
                if list.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                kids.push(pidl_bytes(one[0].as_ref().unwrap()).unwrap());
            }
            let ids: Vec<*const ITEMIDLIST> = kids.iter().map(|k| k.as_ptr() as *const ITEMIDLIST).collect();
            let arr = SHCreateShellItemArrayFromIDLists(&ids).unwrap();
            let copied = run_copy(&Srcs::Items(item_ids(&arr).unwrap()), &s(&out), false, false);
            (sel_paths(Some(&arr)), all_copyable(&arr), copied.map(|(aborted, n, missing, seen)| (aborted, n, missing, seen.left())))
        };
        let got = (std::fs::read(out.join("메모.txt")).ok(), std::fs::read(out.join("DCIM").join("a.jpg")).ok());
        let got_big = std::fs::read(out.join("DCIM").join("big.csv")).unwrap_or_default();
        _ = std::fs::remove_dir_all(&root);
        assert_eq!((picked, can), (Err(Pick::Unreadable), true)); // the case the menu used to turn away
        assert_eq!(copied.unwrap(), (false, 2, vec![], vec![]));
        assert_eq!(got, (Some("가나다 hello".into()), Some(b"not really a jpeg".to_vec())));
        assert!(got_big == big, "{} of {} bytes", got_big.len(), big.len());
    }

    // Alt+F9 (unpack.rs) on a ZIP as a Mac makes it, through the real shell: a folder named in split-up letters, __MACOSX
    // beside it, UTF-8 names not marked. (Here for pack_job as well: its ZIP with the marks taken off.)
    #[test]
    fn mac_zip_unpacked() {
        let root = std::env::temp_dir().join(format!("grids_mac_zip_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let (split, memo) = ("\u{110C}\u{1161}\u{1105}\u{116D}", "\u{1106}\u{1166}\u{1106}\u{1169}.txt"); // 자료, 메모
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        for (d, n, b) in [(split, "보고서.txt", "report"), (split, memo, "memo"), ("__MACOSX", "._a", "mac")] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            std::fs::write(root.join(d).join(n), b).unwrap();
        }
        let zip = root.join(pack_job(&[s(&root.join(split)), s(&root.join("__MACOSX"))], &s(&root), "Archive").ok().unwrap().name);
        let mut z = std::fs::read(&zip).unwrap();
        let u32_at = |z: &[u8], at: usize| u32::from_le_bytes(z[at..at + 4].try_into().unwrap()) as usize;
        let mut p = u32_at(&z, z.len() - 6); // the central directory
        while z[p..].starts_with(b"PK\x01\x02") {
            let local = u32_at(&z, p + 42);
            z[p + 9] &= !8;
            z[local + 7] &= !8;
            p += 46 + u16::from_le_bytes([z[p + 28], z[p + 29]]) as usize;
        }
        std::fs::write(&zip, &z).unwrap();
        let mut r = std::io::Cursor::new(&z);
        let es = zip_entries(&mut r).unwrap();
        let unmarked = unmarked_utf8(&mut r, &es).is_some();
        let said = unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            unpack_work(&[s(&zip)], &s(&out), "X").map(|c| unpack_text(false, &c))
        };
        let tops: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let read = |n: &str| std::fs::read_to_string(out.join("자료").join(n)).ok();
        let (report, inner, same) = (read("보고서.txt"), read(memo), std::fs::read(&zip).unwrap() == z);
        // the shell let go of the copy, so it is deleted (looked for by name: unpack.rs' test makes one of its own meanwhile)
        let ours = format!("{}-", std::process::id());
        let copies = std::fs::read_dir(std::env::temp_dir().join(UNZIP_DIR)).into_iter().flatten().flatten();
        let copies = copies.filter(|e| e.file_name().to_string_lossy().starts_with(&ours)).map(|e| e.path().join(zip.file_name().unwrap()));
        let left: Vec<PathBuf> = copies.filter(|p| p.exists()).collect();
        _ = std::fs::remove_dir_all(&root);
        assert!(unmarked && same);
        assert!(left.is_empty(), "{left:?}");
        let (said, warn) = said.unwrap();
        assert_eq!((tops, report.as_deref(), inner.as_deref()), (vec!["자료".to_string()], Some("report"), Some("memo")), "{said}");
        // "ZIPs with names fixed" is up to the shell: not said where it reads such names itself
        let tail = " · Mac-only __MACOSX folder left out · split-up names: Ctrl+M, 0 in the unpacked folder";
        assert!(said.starts_with("Unpacked 1 archive → 자료 · ") && said.ends_with(tail) && !warn, "{said}");
    }

    // Real files through pack_job: a ZIP name already there is kept, locked files are left out (all of them locked: no
    // ZIP), a ZIP made inside the picked folder doesn't hold itself, a junction alone packs nothing. Everything is read
    // before the folder goes, then asserted. PACK_STOP is never set here: it is global and would stop zip_round_trip too.
    #[test]
    fn pack_job_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("grids_pack_job_{}", std::process::id())); // not under zip_round_trip's
        _ = std::fs::remove_dir_all(&root);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let listing = |d: &Path| {
            let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        let entries = |p: &Path| -> Option<Vec<(String, Vec<u8>)>> {
            let mut f = std::fs::File::open(p).ok()?;
            zip_entries(&mut f)?.iter().map(|e| Some((e.name.clone(), zip_read(&mut f, e, 1 << 20)?))).collect()
        };
        let pair = |n: &str, b: &[u8]| (n.to_string(), b.to_vec());

        // (a) v1.2.zip already there: "v1.2 (2).zip", the old one untouched
        std::fs::create_dir_all(root.join("v1.2")).unwrap();
        std::fs::write(root.join("v1.2").join("x.txt"), b"hello zip").unwrap();
        std::fs::write(root.join("v1.2.zip"), b"keep").unwrap();
        let a = pack_job(&[s(&root.join("v1.2"))], &s(&root), "Archive").map(|c| c.name);
        let a_zip = entries(&root.join("v1.2 (2).zip"));
        let a_kept = std::fs::read(root.join("v1.2.zip")).ok();

        // (b) locked files left out: one deflated, one stored, Office's own lock file (not told); the rest reads back
        let lk = root.join("lock");
        std::fs::create_dir_all(&lk).unwrap();
        std::fs::write(lk.join("a.txt"), b"a").unwrap();
        std::fs::write(lk.join("b.txt"), b"bb").unwrap();
        std::fs::create_dir_all(lk.join("in")).unwrap();
        for (n, b) in [("c.jpg", "ccc"), ("d.jpg", "dddd"), ("~$보고서.xlsx", "lock")] {
            std::fs::write(lk.join("in").join(n), b).unwrap();
        }
        let hold = |n: &str| std::fs::OpenOptions::new().read(true).share_mode(0).open(lk.join(n)).unwrap();
        let pack = |names: &[&str], to: &Path| {
            let all: Vec<String> = names.iter().map(|n| s(&lk.join(n))).collect();
            pack_job(&all, &s(to), "Archive").map(|c| (c.name, c.items, c.bytes, c.left, c.first_left))
        };
        let mut held = vec![hold("in\\~$보고서.xlsx")];
        let quiet = pack(&["in"], &root);
        let quiet_zip = entries(&root.join("in.zip"));
        held.extend([hold("b.txt"), hold("in\\c.jpg")]);
        let b = pack(&["a.txt", "b.txt", "in"], &root);
        let b_raw = std::fs::read(root.join("Archive.zip")).unwrap_or_default();
        let b_zip = entries(&root.join("Archive.zip"));
        // every file locked, a folder among the picked: stopped at the first, no ZIP left
        held.push(hold("in\\d.jpg"));
        let b_before = listing(&lk);
        let none = pack(&["b.txt", "in"], &lk);
        let b_after = listing(&lk);
        drop(held);

        // (c) folder A packed into A\sub: A.zip there, not inside itself
        std::fs::create_dir_all(root.join("A").join("sub")).unwrap();
        std::fs::write(root.join("A").join("f.txt"), b"f").unwrap();
        let c = pack_job(&[s(&root.join("A"))], &s(&root.join("A").join("sub")), "Archive").map(|c| c.name);
        let c_zip = entries(&root.join("A").join("sub").join("A.zip"));

        // (d) only a junction picked: nothing packed, followed or made, counted as a link
        let jd = root.join("jd");
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::create_dir_all(&jd).unwrap();
        std::fs::write(root.join("target").join("t.txt"), b"t").unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(jd.join("j")).arg(root.join("target")).output();
        let linked = made.is_ok_and(|o| o.status.success()) && jd.join("j").join("t.txt").exists();
        let d_before = listing(&jd);
        let d = pack_job(&[s(&jd.join("j"))], &s(&jd), "Archive").map(|c| (c.name, c.items, c.links));
        let d_after = listing(&jd);

        // (e) the same names from several folders: each in whole under its own name, a skipped junction takes none
        let same = root.join("same");
        for (p, b) in [("a/cover.jpg", "1"), ("b/COVER.JPG", "2"), ("c/cover (2).jpg", "3"), ("a/img/x.txt", "4"), ("b/img/x.txt", "5"), ("c/img", "6")] {
            std::fs::create_dir_all(same.join(p).parent().unwrap()).unwrap();
            std::fs::write(same.join(p), b).unwrap();
        }
        std::fs::create_dir_all(same.join("j")).unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(same.join("j").join("img")).arg(root.join("target")).output();
        let e_linked = made.is_ok_and(|o| o.status.success());
        let picked = [("j", "img"), ("a", "cover.jpg"), ("b", "COVER.JPG"), ("c", "cover (2).jpg"), ("a", "img"), ("b", "img"), ("c", "img")];
        let e = pack_job(&picked.map(|(d, n)| s(&same.join(d).join(n))), &s(&same), "Archive").map(|c| (c.name, c.links, c.numbered));
        let e_zip = entries(&same.join("Archive.zip"));

        // (f) a folder that can't be listed: left out by name, the rest packed; no file besides it: no ZIP; with a locked
        // file, both count. Allowed again before anything is asserted, or the folder couldn't be deleted
        let no = root.join("no");
        std::fs::create_dir_all(no.join(r"in\Data")).unwrap();
        std::fs::create_dir_all(no.join(r"in\empty")).unwrap();
        for n in [r"in\Data\secret.txt", r"in\a.txt", r"in\z.txt"] {
            std::fs::write(no.join(n), b"n").unwrap();
        }
        let data = no.join(r"in\Data");
        let icacls = |args: [&str; 2]| std::process::Command::new("icacls").arg(&data).args(args).output().is_ok_and(|o| o.status.success());
        let denied = icacls(["/deny", "*S-1-1-0:(RD)"]) && std::fs::read_dir(&data).is_err();
        let pack = |names: &[&str]| {
            let all: Vec<String> = names.iter().map(|n| s(&no.join(n))).collect();
            pack_job(&all, &s(&no), "Archive").map(|c| (c.name, c.items, c.left, c.first_left)).ok()
        };
        let f = pack(&["in"]);
        let f_zip = entries(&no.join("in.zip"));
        let f_before = listing(&no);
        let f_none = [pack(&[r"in\Data"]), pack(&[r"in\Data", r"in\empty"])];
        let f_after = listing(&no);
        let z_held = std::fs::OpenOptions::new().read(true).share_mode(0).open(no.join(r"in\z.txt"));
        let f_both = pack(&[r"in\a.txt", r"in\Data", r"in\z.txt"]);
        let z_locked = z_held.is_ok();
        drop(z_held);
        let allowed = icacls(["/remove:d", "*S-1-1-0"]);
        _ = std::fs::remove_dir_all(&root);

        assert_eq!(a.ok().as_deref(), Some("v1.2 (2).zip"));
        assert_eq!(a_zip, Some(vec![pair("v1.2/", b""), pair("v1.2/x.txt", b"hello zip")]));
        assert_eq!(a_kept.as_deref(), Some(&b"keep"[..]));
        assert_eq!(quiet.ok(), Some(("in.zip".into(), 1, 7, 0, String::new())));
        assert_eq!(quiet_zip, Some(vec![pair("in/", b""), pair("in/c.jpg", b"ccc"), pair("in/d.jpg", b"dddd")]));
        assert_eq!(b.ok(), Some(("Archive.zip".into(), 2, 5, 2, "b.txt".into())));
        assert_eq!(b_zip, Some(vec![pair("a.txt", b"a"), pair("in/", b""), pair("in/d.jpg", b"dddd")]));
        assert_eq!(b_raw[b_raw.len() - 14..b_raw.len() - 10], [3, 0, 3, 0]); // the end record's two entry counts
        assert!(matches!(&none, Err(PackFail::Io(_, p)) if p.ends_with("b.txt")), "{none:?}");
        assert_eq!(b_after, b_before);
        assert_eq!(c.ok().as_deref(), Some("A.zip"));
        assert_eq!(c_zip, Some(vec![pair("A/", b""), pair("A/f.txt", b"f"), pair("A/sub/", b"")]));
        assert!(linked);
        assert_eq!(d.ok(), Some((String::new(), 1, 1)));
        assert_eq!(d_after, d_before);
        assert!(e_linked);
        assert_eq!(e.ok(), Some(("Archive.zip".into(), 1, 3)));
        let want = [
            pair("cover.jpg", b"1"),
            pair("COVER (3).JPG", b"2"),
            pair("cover (2).jpg", b"3"),
            pair("img/", b""),
            pair("img/x.txt", b"4"),
            pair("img (2)/", b""),
            pair("img (2)/x.txt", b"5"),
            pair("img (3)", b"6"),
        ];
        assert_eq!(e_zip, Some(want.to_vec()));
        assert!(denied && z_locked && allowed, "{denied} {z_locked} {allowed}");
        let data = || r"Data\".to_string();
        assert_eq!(f, Some(("in.zip".into(), 1, 1, data())));
        assert_eq!(f_zip, Some(vec![pair("in/", b""), pair("in/a.txt", b"n"), pair("in/empty/", b""), pair("in/z.txt", b"n")]));
        assert_eq!(f_none, [Some((String::new(), 0, 1, data())), Some((String::new(), 1, 1, data()))]);
        assert_eq!(f_after, f_before);
        assert_eq!(f_both, Some(("Archive.zip".into(), 1, 2, data())));
    }

    #[test]
    fn same_names() {
        let it = |name: &str, dir| Item { name: name.into(), path: String::new(), dir, size: 0, ft: 0 };
        // the most that can be picked, all of one name: each its own, none empty
        let mut v: Vec<Item> = (0..10_000).map(|_| it("cover.jpg", false)).collect();
        assert_eq!(number_same(&mut v, &(0..10_000).collect::<Vec<_>>()), 9_999);
        assert_eq!((v[0].name.as_str(), v[1].name.as_str(), v[9_999].name.as_str()), ("cover.jpg", "cover (2).jpg", "cover (10000).jpg"));
        assert_eq!(v.iter().map(|t| &t.name).collect::<HashSet<_>>().len(), 10_000);
        // a folder's number goes at the end
        let mut v = [it("v1.2/", true), it("V1.2/", true), it("V1.2/v1.2", false)];
        assert_eq!(number_same(&mut v, &[0, 1]), 1);
        assert_eq!(v.map(|t| t.name), ["v1.2/", "V1.2 (2)/", "V1.2 (2)/v1.2"]);
    }

    #[test]
    fn pack_texts() {
        let c = Packed { name: "사진.zip".into(), items: 3, bytes: 13_002_342, zip: 10_276_045, online: 1, ..Default::default() };
        assert_eq!(pack_text(true, &c), ("3개를 ZIP으로 묶었습니다 → 사진.zip (12.4 MB → 9.8 MB) · 온라인 전용 1개 건너뜀".into(), true));
        let c = Packed { name: "a.zip".into(), items: 1, bytes: 10, zip: 120, ..Default::default() };
        assert_eq!(pack_text(false, &c), ("Packed 1 item into a ZIP → a.zip (10 B → 120 B)".into(), false));
        assert!(pack_text(false, &Packed { items: 1, links: 1, ..Default::default() }).1);
        // numbered: said, not a warning
        let c = Packed { name: "a.zip".into(), items: 10, bytes: 10, zip: 120, numbered: 9, ..Default::default() };
        assert_eq!(pack_text(false, &c), ("Packed 10 items into a ZIP → a.zip (10 B → 120 B) · 9 with the same name numbered".into(), false));
        assert_eq!(pack_text(true, &c), ("10개를 ZIP으로 묶었습니다 → a.zip (10 B → 120 B) · 이름이 겹친 9개는 번호를 붙임".into(), false));
        // left out: a warning naming the first, as both READMEs quote it
        let mut c = Packed { name: "a.zip".into(), items: 3, bytes: 10, zip: 120, left: 2, first_left: "mail.pst".into(), ..Default::default() };
        assert_eq!(pack_text(false, &c), ("Packed 3 items into a ZIP → a.zip (10 B → 120 B) · 2 unreadable left out: mail.pst and 1 more".into(), true));
        assert!(include_str!("../README.md").contains("`2 unreadable left out: mail.pst and 1 more`"));
        c.first_left = "메일.pst".into();
        assert_eq!(pack_text(true, &c), ("3개를 ZIP으로 묶었습니다 → a.zip (10 B → 120 B) · 못 읽은 2개 빠짐: 메일.pst 외 1개".into(), true));
        assert!(include_str!("../README.ko.md").contains("`못 읽은 2개 빠짐: 메일.pst 외 1개`"));
        c.left = 1;
        assert!(pack_text(true, &c).0.ends_with(" · 못 읽은 1개 빠짐: 메일.pst") && pack_text(false, &c).0.ends_with(" · 1 unreadable left out: 메일.pst"));
    }
}
