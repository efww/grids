//! Grouped view over a sorted, filtered index.
//!
//! The index is built in one pass: each item keeps its place inside its group,
//! and only the groups are reordered. Item records are not copied. Layout is a
//! prefix sum, so a scroll, a hit, or a collapse does not walk the folder.
//!
//! Name groups follow Explorer's letter ranges, with Hangul choseong and
//! Japanese gojuon rows for the scripts this app ships in. Date groups use the
//! same eight buckets Explorer shows, most specific first. Size groups use
//! Explorer's byte thresholds. A folder has no size, so it is Unspecified.

use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::{FILETIME, PROPERTYKEY, SYSTEMTIME};
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::Time::FileTimeToSystemTime;

use super::layout::PxRect;

/// 10 KiB, 100 KiB, 1 MiB, 16 MiB, 128 MiB. The upper edge stays in the smaller bucket.
pub(crate) const TINY_MAX: u64 = 10 * 1024;
pub(crate) const SMALL_MAX: u64 = 100 * 1024;
pub(crate) const MEDIUM_MAX: u64 = 1024 * 1024;
pub(crate) const LARGE_MAX: u64 = 16 * 1024 * 1024;
pub(crate) const HUGE_MAX: u64 = 128 * 1024 * 1024;

/// Group header height at 96 DPI in the icon views only. Details group headers use
/// [`DETAIL_HEADER_DIP`].
pub(crate) const HEADER_DIP: i32 = 32;

/// Details group header height at 96 DPI. Explorer's details group header is 32 px at 96 DPI
/// (measured: rule-to-rule pitch 53/74/95 px for groups of 1/2/3 items with 21 px rows).
pub(crate) const DETAIL_HEADER_DIP: i32 = 32;

const KO_JAMO: [char; 19] = ['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
const JA_ROW: [char; 10] = ['あ', 'か', 'さ', 'た', 'な', 'は', 'ま', 'や', 'ら', 'わ'];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum GroupKey {
    None,
    Name,
    Date,
    Type,
    Size,
}

impl GroupKey {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            GroupKey::None => "none",
            GroupKey::Name => "name",
            GroupKey::Date => "date",
            GroupKey::Type => "type",
            GroupKey::Size => "size",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupDir {
    Asc,
    Desc,
}

impl GroupDir {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            GroupDir::Asc => "asc",
            GroupDir::Desc => "desc",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GroupSpec {
    pub key: GroupKey,
    pub dir: GroupDir,
}

impl Default for GroupSpec {
    fn default() -> Self {
        Self { key: GroupKey::None, dir: GroupDir::Asc }
    }
}

impl GroupSpec {
    pub(crate) fn grouped(self) -> bool {
        self.key != GroupKey::None
    }
}

/// `name`, `name-desc`, `date`, `date-modified`, `type-asc`, `size`, `none`.
pub(crate) fn parse_spec(text: &str) -> Option<GroupSpec> {
    let text = text.trim().to_ascii_lowercase().replace('_', "-");
    let (body, dir) = if let Some(body) = text.strip_suffix("-desc") {
        (body.trim_end_matches('-').trim(), GroupDir::Desc)
    } else if let Some(body) = text.strip_suffix("-asc") {
        (body.trim_end_matches('-').trim(), GroupDir::Asc)
    } else {
        (text.as_str(), GroupDir::Asc)
    };
    let key = match body.trim() {
        "none" | "off" => GroupKey::None,
        "name" => GroupKey::Name,
        "date" | "modified" | "date-modified" | "datemodified" => GroupKey::Date,
        "type" => GroupKey::Type,
        "size" => GroupKey::Size,
        _ => return None,
    };
    Some(GroupSpec { key, dir })
}

/// Shell group column text: `guid/pid=dir`, or empty when grouping is off.
/// Same shape the hosted list writes into folder-views.json.
pub(crate) fn to_group_text(spec: GroupSpec) -> String {
    let Some(key) = property_key(spec.key) else { return String::new() };
    let dir = if spec.dir == GroupDir::Asc { 1 } else { -1 };
    format!("{:?}/{}={dir}", key.fmtid, key.pid)
}

/// `""` and a property this list does not group by both become "not grouped".
pub(crate) fn from_group_text(text: &str) -> GroupSpec {
    let text = text.trim();
    if text.is_empty() {
        return GroupSpec::default();
    }
    let (_, sort) = crate::parse_cols(&format!(";{text}"));
    let Some((key, dir)) = sort.into_iter().next() else { return GroupSpec::default() };
    let which = match key.pid {
        pid if pid == crate::folderview::PKEY_ItemNameDisplay.pid && key.fmtid == crate::folderview::PKEY_ItemNameDisplay.fmtid => GroupKey::Name,
        pid if pid == crate::folderview::PKEY_DateModified.pid && key.fmtid == crate::folderview::PKEY_DateModified.fmtid => GroupKey::Date,
        pid if pid == crate::folderview::PKEY_ItemTypeText.pid && key.fmtid == crate::folderview::PKEY_ItemTypeText.fmtid => GroupKey::Type,
        pid if pid == crate::folderview::PKEY_Size.pid && key.fmtid == crate::folderview::PKEY_Size.fmtid => GroupKey::Size,
        _ => return GroupSpec::default(),
    };
    GroupSpec { key: which, dir: if dir >= 0 { GroupDir::Asc } else { GroupDir::Desc } }
}

fn property_key(key: GroupKey) -> Option<PROPERTYKEY> {
    Some(match key {
        GroupKey::None => return None,
        GroupKey::Name => crate::folderview::PKEY_ItemNameDisplay,
        GroupKey::Date => crate::folderview::PKEY_DateModified,
        GroupKey::Type => crate::folderview::PKEY_ItemTypeText,
        GroupKey::Size => crate::folderview::PKEY_Size,
    })
}

/// Collapse set key: the group kind plus the band id, so Name "other" and Size "other" stay apart.
pub(crate) fn collapse_token(key: GroupKey, id: &str) -> String {
    format!("{}|{id}", key.as_str())
}

pub(crate) fn is_collapsed(set: &HashSet<String>, key: GroupKey, id: &str) -> bool {
    set.contains(&collapse_token(key, id))
}

/// Returns true when the band is collapsed after the call.
pub(crate) fn toggle_collapsed(set: &mut HashSet<String>, key: GroupKey, id: &str) -> bool {
    let token = collapse_token(key, id);
    if !set.remove(&token) {
        set.insert(token);
        true
    } else {
        false
    }
}

pub(crate) fn header_text(name: &str, count: u32) -> String {
    format!("{name} ({count})")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum NameBucket {
    Digit,
    Ah,
    Ip,
    Qz,
    Ko(u8),
    Ja(u8),
    Cjk,
    Other,
}

impl NameBucket {
    pub(crate) fn rank(self) -> i32 {
        match self {
            NameBucket::Digit => 0,
            NameBucket::Ah => 1,
            NameBucket::Ip => 2,
            NameBucket::Qz => 3,
            NameBucket::Ko(n) => 100 + n as i32,
            NameBucket::Ja(n) => 200 + n as i32,
            NameBucket::Cjk => 300,
            NameBucket::Other => 400,
        }
    }

    pub(crate) fn id(self) -> String {
        match self {
            NameBucket::Digit => "name:digit".into(),
            NameBucket::Ah => "name:ah".into(),
            NameBucket::Ip => "name:ip".into(),
            NameBucket::Qz => "name:qz".into(),
            NameBucket::Ko(n) => format!("name:ko:{n}"),
            NameBucket::Ja(n) => format!("name:ja:{n}"),
            NameBucket::Cjk => "name:cjk".into(),
            NameBucket::Other => "name:other".into(),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            NameBucket::Digit => "0-9".into(),
            NameBucket::Ah => "A-H".into(),
            NameBucket::Ip => "I-P".into(),
            NameBucket::Qz => "Q-Z".into(),
            NameBucket::Ko(n) => KO_JAMO.get(n as usize).map(|ch| ch.to_string()).unwrap_or_else(|| "ㄱ".into()),
            NameBucket::Ja(n) => JA_ROW.get(n as usize).map(|ch| ch.to_string()).unwrap_or_else(|| "あ".into()),
            NameBucket::Cjk => crate::tr(crate::Key::GroupHan).to_string(),
            NameBucket::Other => crate::tr(crate::Key::GroupOther).to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DateBucket {
    Today,
    Yesterday,
    EarlierWeek,
    LastWeek,
    EarlierMonth,
    LastMonth,
    EarlierYear,
    LongAgo,
}

impl DateBucket {
    pub(crate) fn rank(self) -> i32 {
        self as i32
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            DateBucket::Today => "date:today",
            DateBucket::Yesterday => "date:yesterday",
            DateBucket::EarlierWeek => "date:earlier-week",
            DateBucket::LastWeek => "date:last-week",
            DateBucket::EarlierMonth => "date:earlier-month",
            DateBucket::LastMonth => "date:last-month",
            DateBucket::EarlierYear => "date:earlier-year",
            DateBucket::LongAgo => "date:long-ago",
        }
    }

    fn lang(self) -> crate::Key {
        match self {
            DateBucket::Today => crate::Key::GroupToday,
            DateBucket::Yesterday => crate::Key::GroupYesterday,
            DateBucket::EarlierWeek => crate::Key::GroupEarlierWeek,
            DateBucket::LastWeek => crate::Key::GroupLastWeek,
            DateBucket::EarlierMonth => crate::Key::GroupEarlierMonth,
            DateBucket::LastMonth => crate::Key::GroupLastMonth,
            DateBucket::EarlierYear => crate::Key::GroupEarlierYear,
            DateBucket::LongAgo => crate::Key::GroupLongAgo,
        }
    }

    pub(crate) fn label(self) -> String {
        crate::tr(self.lang()).to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SizeBucket {
    Unspecified,
    Empty,
    Tiny,
    Small,
    Medium,
    Large,
    Huge,
    Gigantic,
}

impl SizeBucket {
    pub(crate) fn rank(self) -> i32 {
        self as i32
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            SizeBucket::Unspecified => "size:unspecified",
            SizeBucket::Empty => "size:empty",
            SizeBucket::Tiny => "size:tiny",
            SizeBucket::Small => "size:small",
            SizeBucket::Medium => "size:medium",
            SizeBucket::Large => "size:large",
            SizeBucket::Huge => "size:huge",
            SizeBucket::Gigantic => "size:gigantic",
        }
    }

    fn lang(self) -> crate::Key {
        match self {
            SizeBucket::Unspecified => crate::Key::GroupUnspecified,
            SizeBucket::Empty => crate::Key::GroupEmpty,
            SizeBucket::Tiny => crate::Key::GroupTiny,
            SizeBucket::Small => crate::Key::GroupSmall,
            SizeBucket::Medium => crate::Key::GroupMedium,
            SizeBucket::Large => crate::Key::GroupLarge,
            SizeBucket::Huge => crate::Key::GroupHuge,
            SizeBucket::Gigantic => crate::Key::GroupGigantic,
        }
    }

    pub(crate) fn label(self) -> String {
        crate::tr(self.lang()).to_string()
    }
}

/// What one item contributes. `Type` carries the model's type token; its label is filled once per group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SlotKey {
    Name(NameBucket),
    Date(DateBucket),
    Size(SizeBucket),
    Type(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Civil {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Civil {
    pub(crate) fn ymd(year: i32, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    pub(crate) fn to_days(self) -> i32 {
        days_from_civil(self.year, self.month as u32, self.day as u32)
    }

    pub(crate) fn from_days(days: i32) -> Self {
        civil_from_days(days)
    }

    pub(crate) fn add_days(self, delta: i32) -> Self {
        Self::from_days(self.to_days().saturating_add(delta))
    }

    /// 0 = Sunday … 6 = Saturday. 1970-01-01 is Thursday.
    pub(crate) fn weekday(self) -> u8 {
        self.to_days().rem_euclid(7).saturating_add(4).rem_euclid(7) as u8
    }
}

/// First character of a UTF-16 file name. A truncated pair is ignored.
pub(crate) fn first_char(units: &[u16]) -> Option<char> {
    char::decode_utf16(units.iter().copied()).next()?.ok()
}

pub(crate) fn name_bucket(ch: char) -> NameBucket {
    if is_digit(ch) {
        return NameBucket::Digit;
    }
    if let Some(letter) = latin_letter(ch) {
        return match letter {
            'A'..='H' => NameBucket::Ah,
            'I'..='P' => NameBucket::Ip,
            'Q'..='Z' => NameBucket::Qz,
            _ => NameBucket::Other,
        };
    }
    if let Some(index) = hangul_choseong(ch) {
        return NameBucket::Ko(index);
    }
    if let Some(index) = kana_row(ch) {
        return NameBucket::Ja(index);
    }
    if is_cjk(ch) {
        return NameBucket::Cjk;
    }
    NameBucket::Other
}

/// Most specific bucket wins. `week_starts` is 0 = Sunday … 6 = Saturday.
/// A date after `now` shares Today: the list has no Future group.
pub(crate) fn date_bucket(item: Civil, now: Civil, week_starts: u8) -> DateBucket {
    let item_d = item.to_days();
    let today = now.to_days();
    if item_d >= today {
        return DateBucket::Today;
    }
    if item_d == today - 1 {
        return DateBucket::Yesterday;
    }
    let start_this = start_of_week(now, week_starts).to_days();
    let start_last = start_this - 7;
    if item_d >= start_this {
        return DateBucket::EarlierWeek;
    }
    if item_d >= start_last {
        return DateBucket::LastWeek;
    }
    let start_month = Civil::ymd(now.year, now.month, 1).to_days();
    let start_last_month = month_start(now, -1).to_days();
    let start_year = Civil::ymd(now.year, 1, 1).to_days();
    if item_d >= start_month {
        return DateBucket::EarlierMonth;
    }
    if item_d >= start_last_month {
        return DateBucket::LastMonth;
    }
    if item_d >= start_year {
        return DateBucket::EarlierYear;
    }
    DateBucket::LongAgo
}

pub(crate) fn size_bucket(bytes: u64, folder: bool) -> SizeBucket {
    if folder {
        return SizeBucket::Unspecified;
    }
    if bytes == 0 {
        return SizeBucket::Empty;
    }
    if bytes <= TINY_MAX {
        return SizeBucket::Tiny;
    }
    if bytes <= SMALL_MAX {
        return SizeBucket::Small;
    }
    if bytes <= MEDIUM_MAX {
        return SizeBucket::Medium;
    }
    if bytes <= LARGE_MAX {
        return SizeBucket::Large;
    }
    if bytes <= HUGE_MAX {
        return SizeBucket::Huge;
    }
    SizeBucket::Gigantic
}

pub(crate) fn start_of_week(day: Civil, week_starts: u8) -> Civil {
    let delta = (day.weekday() as i32 - (week_starts as i32).rem_euclid(7)).rem_euclid(7);
    day.add_days(-delta)
}

fn month_start(day: Civil, delta_months: i32) -> Civil {
    let mut month = day.month as i32 - 1 + delta_months;
    let mut year = day.year;
    while month < 0 {
        month += 12;
        year -= 1;
    }
    while month > 11 {
        month -= 12;
        year += 1;
    }
    Civil::ymd(year, (month + 1) as u8, 1)
}

fn is_digit(ch: char) -> bool {
    ch.is_ascii_digit() || ('\u{FF10}'..='\u{FF19}').contains(&ch)
}

fn latin_letter(ch: char) -> Option<char> {
    let upper = fold_latin(ch)?;
    upper.is_ascii_uppercase().then_some(upper)
}

fn fold_latin(ch: char) -> Option<char> {
    let ascii = ch.to_ascii_uppercase();
    if ascii.is_ascii_alphabetic() && ch.is_ascii() {
        return Some(ascii);
    }
    if ('\u{FF21}'..='\u{FF3A}').contains(&ch) {
        return Some(char::from_u32(ch as u32 - 0xFF21 + 'A' as u32)?);
    }
    if ('\u{FF41}'..='\u{FF5A}').contains(&ch) {
        return Some(char::from_u32(ch as u32 - 0xFF41 + 'A' as u32)?);
    }
    let base = match ch {
        'À'..='Å' | 'à'..='å' => 'A',
        'Æ' | 'æ' => 'A',
        'Ç' | 'ç' => 'C',
        'È'..='Ë' | 'è'..='ë' => 'E',
        'Ì'..='Ï' | 'ì'..='ï' => 'I',
        'Ñ' | 'ñ' => 'N',
        'Ò'..='Ö' | 'ò'..='ö' | 'Ø' | 'ø' => 'O',
        'Ù'..='Ü' | 'ù'..='ü' => 'U',
        'Ý' | 'ý' | 'Ÿ' | 'ÿ' => 'Y',
        _ => return None,
    };
    Some(base)
}

fn hangul_choseong(ch: char) -> Option<u8> {
    let code = ch as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        return Some(((code - 0xAC00) / 588) as u8);
    }
    if (0x1100..=0x1112).contains(&code) {
        return Some((code - 0x1100) as u8);
    }
    let index = match ch {
        'ㄱ' => 0,
        'ㄲ' => 1,
        'ㄴ' => 2,
        'ㄷ' => 3,
        'ㄸ' => 4,
        'ㄹ' => 5,
        'ㅁ' => 6,
        'ㅂ' => 7,
        'ㅃ' => 8,
        'ㅅ' => 9,
        'ㅆ' => 10,
        'ㅇ' => 11,
        'ㅈ' => 12,
        'ㅉ' => 13,
        'ㅊ' => 14,
        'ㅋ' => 15,
        'ㅌ' => 16,
        'ㅍ' => 17,
        'ㅎ' => 18,
        _ => return None,
    };
    Some(index)
}

fn kana_row(ch: char) -> Option<u8> {
    let code = ch as u32;
    let hira = if (0x3041..=0x3093).contains(&code) {
        code
    } else if (0x30A1..=0x30F3).contains(&code) {
        code - 0x60
    } else {
        return halfwidth_kana(ch);
    };
    let row = match hira {
        0x3041..=0x304A => 0,
        0x304B..=0x3054 => 1,
        0x3055..=0x305E => 2,
        0x305F..=0x3069 => 3,
        0x306A..=0x306E => 4,
        0x306F..=0x307D => 5,
        0x307E..=0x3082 => 6,
        0x3083..=0x3088 => 7,
        0x3089..=0x308D => 8,
        0x308E..=0x3093 => 9,
        _ => return None,
    };
    Some(row)
}

fn halfwidth_kana(ch: char) -> Option<u8> {
    let row = match ch {
        '\u{FF67}'..='\u{FF6B}' | '\u{FF71}'..='\u{FF75}' => 0,
        '\u{FF76}'..='\u{FF7A}' => 1,
        '\u{FF7B}'..='\u{FF7F}' => 2,
        '\u{FF80}'..='\u{FF84}' => 3,
        '\u{FF85}'..='\u{FF89}' => 4,
        '\u{FF8A}'..='\u{FF8E}' => 5,
        '\u{FF8F}'..='\u{FF93}' => 6,
        '\u{FF6C}'..='\u{FF6E}' | '\u{FF94}'..='\u{FF96}' => 7,
        '\u{FF97}'..='\u{FF9B}' => 8,
        '\u{FF66}' | '\u{FF9C}'..='\u{FF9D}' => 9,
        _ => return None,
    };
    Some(row)
}

fn is_cjk(ch: char) -> bool {
    let code = ch as u32;
    (0x3400..=0x4DBF).contains(&code) || (0x4E00..=0x9FFF).contains(&code) || (0xF900..=0xFAFF).contains(&code)
}

/// One group. `item_start` indexes the grouped item vector, which is the window's row list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Band {
    pub id: String,
    pub name: String,
    pub count: u32,
    pub item_start: u32,
    pub item_len: u32,
    pub collapsed: bool,
    pub rank: i32,
}

/// Where one details row or one icon hit landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Miss,
    Header(usize),
    Item(usize),
}

/// Prefix sums for one grouped index. Empty `bands` means the list is not grouped.
#[derive(Clone, Debug)]
pub(crate) struct Flow {
    pub bands: Vec<Band>,
    /// Visual rows before each band, plus the total at the end.
    detail: Vec<u32>,
    /// Content y of each band header, plus the content height at the end.
    icon: Vec<i32>,
    pub columns: usize,
    pub cell_w: i32,
    /// Tall icon row, or the uniform row. A short grouped row is below this.
    pub cell_h: i32,
    pub group_h: i32,
    /// Left inset of icon cells. Details stays 0. Icon groups use the same 14 DIP as the flat grid.
    pub origin_x: i32,
    /// Per band, y of each icon row under that band's header, plus the grid
    /// height at the end. Empty means every row is [`Flow::cell_h`].
    row_y: Vec<Vec<i32>>,
    /// Listing epoch this flow was built for. Zero until the window assigns it.
    pub built: u64,
}

impl Flow {
    pub(crate) fn clear() -> Self {
        Self {
            bands: Vec::new(),
            detail: vec![0],
            icon: vec![0],
            columns: 1,
            cell_w: 1,
            cell_h: 1,
            group_h: HEADER_DIP,
            origin_x: 0,
            row_y: Vec::new(),
            built: 0,
        }
    }

    pub(crate) fn detail_len(&self) -> usize {
        *self.detail.last().unwrap_or(&0) as usize
    }

    pub(crate) fn content_h(&self) -> i32 {
        *self.icon.last().unwrap_or(&0)
    }

    /// True when every icon row uses [`Flow::cell_h`]. A mixed short/tall group does not blit.
    pub(crate) fn uniform_icons(&self) -> bool {
        let tall = self.cell_h;
        self.row_y.iter().all(|tops| tops.len() < 2 || tops.windows(2).all(|pair| pair[1].saturating_sub(pair[0]) == tall))
    }

    pub(crate) fn item_h(&self, item: usize) -> i32 {
        let Some(band) = self.band_of_item(item) else { return self.cell_h.max(1) };
        let columns = self.columns.max(1);
        let start = self.bands.get(band).map(|item| item.item_start as usize).unwrap_or(0);
        let row = item.saturating_sub(start) / columns;
        self.row_h_at(band, row)
    }

    fn row_h_at(&self, band: usize, row: usize) -> i32 {
        if let Some(tops) = self.row_y.get(band) {
            if tops.len() > row + 1 {
                return tops[row + 1].saturating_sub(tops[row]).max(1);
            }
        }
        self.cell_h.max(1)
    }

    fn row_y_at(&self, band: usize, row: usize) -> i32 {
        if let Some(tops) = self.row_y.get(band) {
            if let Some(y) = tops.get(row) {
                return *y;
            }
        }
        (row as i32).saturating_mul(self.cell_h.max(1))
    }

    fn row_index_at(&self, band: usize, local: i32) -> Option<usize> {
        let tops = self.row_y.get(band)?;
        if tops.len() < 2 || local < 0 {
            return None;
        }
        let end = *tops.last().unwrap_or(&0);
        if local >= end {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = tops.len() - 1;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if tops[mid] <= local { lo = mid; } else { hi = mid; }
        }
        Some(lo)
    }

    pub(crate) fn place_details(&self, visual: usize) -> Place {
        let Some(band) = self.band_at_detail(visual) else { return Place::Miss };
        let header = self.detail[band] as usize;
        if visual == header {
            return Place::Header(band);
        }
        if self.bands[band].collapsed {
            return Place::Miss;
        }
        let offset = visual - header - 1;
        let index = self.bands[band].item_start as usize + offset;
        if index >= (self.bands[band].item_start + self.bands[band].item_len) as usize {
            Place::Miss
        } else {
            Place::Item(index)
        }
    }

    pub(crate) fn detail_row_of_item(&self, item: usize) -> Option<usize> {
        let band = self.band_of_item(item)?;
        let header = self.detail[band] as usize;
        if self.bands[band].collapsed {
            return Some(header);
        }
        let offset = item - self.bands[band].item_start as usize;
        Some(header + 1 + offset)
    }

    /// Listing-row anchor for a visual row: the item itself, or the first item of a header.
    pub(crate) fn anchor_item(&self, visual: usize) -> Option<usize> {
        match self.place_details(visual) {
            Place::Item(index) => Some(index),
            Place::Header(band) => Some(self.bands.get(band)?.item_start as usize),
            Place::Miss => None,
        }
    }

    pub(crate) fn detail_hit(&self, y: i32, column_header: i32, row_h: i32, top: usize) -> Place {
        if y < column_header || row_h <= 0 {
            return Place::Miss;
        }
        let group_h = self.detail_group_h(row_h);
        let px = self.detail_px_top(top, row_h, group_h).saturating_add(y - column_header);
        match self.detail_visual_at_px(px, row_h, group_h) {
            Some(visual) => self.place_details(visual),
            None => Place::Miss,
        }
    }

    /// Number of details group headers strictly above visual row `visual` (visual may equal detail_len()).
    fn detail_headers_before(&self, visual: usize) -> usize {
        let bands = self.bands.len();
        if bands == 0 { return 0; }
        if visual >= self.detail_len() { return bands; }
        let Some(band) = self.band_at_detail(visual) else { return 0 };
        if visual == self.detail[band] as usize { band } else { band + 1 }
    }

    /// Pixel offset of the top of details visual row `visual` from the top of the content.
    /// Header rows are `group_h` tall, item rows `row_h` tall.
    pub(crate) fn detail_px_top(&self, visual: usize, row_h: i32, group_h: i32) -> i32 {
        let visual = visual.min(self.detail_len());
        let headers = self.detail_headers_before(visual);
        let items = visual.saturating_sub(headers);
        (headers as i32).saturating_mul(group_h.max(0)).saturating_add((items as i32).saturating_mul(row_h.max(0)))
    }

    /// Height of details visual row `visual`.
    pub(crate) fn detail_px_h(&self, visual: usize, row_h: i32, group_h: i32) -> i32 {
        match self.place_details(visual) {
            Place::Header(_) => group_h,
            _ => row_h,
        }
    }

    /// Total pixel height of the grouped details content.
    pub(crate) fn detail_content_px(&self, row_h: i32, group_h: i32) -> i32 {
        self.detail_px_top(self.detail_len(), row_h, group_h)
    }

    /// Client y of the top of details visual row `visual` when `top` is the first visual row.
    pub(crate) fn detail_screen_y(&self, visual: usize, top: usize, column_header: i32, row_h: i32, group_h: i32) -> i32 {
        column_header.saturating_add(self.detail_px_top(visual, row_h, group_h)).saturating_sub(self.detail_px_top(top, row_h, group_h))
    }

    /// Details visual row whose vertical span contains content pixel `px` (from content top). None past the end.
    pub(crate) fn detail_visual_at_px(&self, px: i32, row_h: i32, group_h: i32) -> Option<usize> {
        if px < 0 || row_h <= 0 || px >= self.detail_content_px(row_h, group_h) { return None; }
        let len = self.detail_len();
        let mut lo = 0usize;
        let mut hi = len; // exclusive
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.detail_px_top(mid, row_h, group_h) <= px { lo = mid; } else { hi = mid; }
        }
        Some(lo)
    }

    /// Largest first visual row that still keeps the end of the content at or below the body bottom.
    /// The result is aligned to a visual row top. 0 when everything fits.
    pub(crate) fn detail_max_top(&self, body_h: i32, row_h: i32, group_h: i32) -> usize {
        let content = self.detail_content_px(row_h, group_h);
        if content <= body_h || row_h <= 0 { return 0; }
        let want = content - body_h.max(0);
        // smallest visual whose top is >= want
        let len = self.detail_len();
        let mut t = 0usize;
        while t < len && self.detail_px_top(t, row_h, group_h) < want { t += 1; }
        t
    }

    /// Visual rows [start, end) that intersect the body when `top` is first, plus one extra row below.
    pub(crate) fn detail_visible_band(&self, top: usize, body_h: i32, row_h: i32, group_h: i32) -> (usize, usize) {
        let len = self.detail_len();
        let start = top.min(len);
        if body_h <= 0 || row_h <= 0 { return (start, start); }
        let limit = self.detail_px_top(start, row_h, group_h).saturating_add(body_h);
        let mut end = start;
        while end < len && self.detail_px_top(end, row_h, group_h) < limit { end += 1; }
        (start, end.saturating_add(1).min(len))
    }

    /// Number of visual rows from `top` that are fully inside the body (at least 1).
    pub(crate) fn detail_full_rows(&self, top: usize, body_h: i32, row_h: i32, group_h: i32) -> usize {
        let len = self.detail_len();
        let base = self.detail_px_top(top, row_h, group_h);
        let mut n = 0usize;
        let mut v = top;
        while v < len && self.detail_px_top(v, row_h, group_h).saturating_add(self.detail_px_h(v, row_h, group_h)) - base <= body_h { n += 1; v += 1; }
        n.max(1)
    }

    /// Scroll so details visual row `visual` is fully visible, moving as little as possible. Returns the new top.
    pub(crate) fn detail_reveal(&self, visual: usize, top: usize, body_h: i32, row_h: i32, group_h: i32) -> usize {
        let len = self.detail_len();
        if len == 0 || row_h <= 0 { return 0; }
        let visual = visual.min(len - 1);
        let mut top = top.min(self.detail_max_top(body_h, row_h, group_h));
        if visual < top { top = visual; }
        let bottom = self.detail_px_top(visual, row_h, group_h).saturating_add(self.detail_px_h(visual, row_h, group_h));
        while top < visual && bottom - self.detail_px_top(top, row_h, group_h) > body_h { top += 1; }
        top.min(self.detail_max_top(body_h, row_h, group_h))
    }

    /// Details group header height scaled like `row_h` (row_h is 21 DIP scaled by DPI).
    pub(crate) fn detail_group_h(&self, row_h: i32) -> i32 {
        ((row_h as i64 * DETAIL_HEADER_DIP as i64 + 10) / 21).max(1) as i32
    }

    pub(crate) fn icon_hit(&self, x: i32, y: i32, scroll: i32) -> Place {
        if x < 0 || y < 0 || self.group_h <= 0 {
            return Place::Miss;
        }
        let content = scroll.saturating_add(y);
        let Some(band) = self.band_at_icon(content) else { return Place::Miss };
        let top = self.icon[band];
        if content < top.saturating_add(self.group_h) {
            return Place::Header(band);
        }
        if self.bands[band].collapsed || self.cell_h <= 0 || self.columns == 0 {
            return Place::Miss;
        }
        let local_x = x.saturating_sub(self.origin_x);
        if local_x < 0 {
            return Place::Miss;
        }
        let local = content - top - self.group_h;
        let row = if self.row_y.get(band).is_some_and(|tops| tops.len() > 1) {
            let Some(row) = self.row_index_at(band, local) else { return Place::Miss };
            row
        } else {
            (local / self.cell_h) as usize
        };
        let col = (local_x / self.cell_w.max(1)) as usize;
        if col >= self.columns {
            return Place::Miss;
        }
        let offset = row.saturating_mul(self.columns).saturating_add(col);
        if offset >= self.bands[band].item_len as usize {
            return Place::Miss;
        }
        Place::Item(self.bands[band].item_start as usize + offset)
    }

    /// Cell origin in content coordinates. `None` when the item is inside a collapsed band.
    pub(crate) fn item_origin(&self, item: usize) -> Option<(i32, i32)> {
        let band = self.band_of_item(item)?;
        if self.bands[band].collapsed || self.columns == 0 || self.cell_h <= 0 {
            return None;
        }
        let offset = item - self.bands[band].item_start as usize;
        let col = offset % self.columns;
        let row = offset / self.columns;
        let x = self.origin_x.saturating_add(col as i32 * self.cell_w.max(1));
        let y = self.icon[band].saturating_add(self.group_h).saturating_add(self.row_y_at(band, row));
        Some((x, y))
    }

    pub(crate) fn header_content_y(&self, band: usize) -> Option<i32> {
        self.icon.get(band).copied()
    }

    pub(crate) fn detail_header(&self, band: usize) -> Option<usize> {
        self.detail.get(band).map(|row| *row as usize)
    }

    pub(crate) fn reveal_scroll(&self, item: usize, scroll: i32, body: i32) -> i32 {
        let Some((_, y)) = self.item_origin(item) else {
            let band = self.band_of_item(item).unwrap_or(0);
            let y = self.icon.get(band).copied().unwrap_or(0);
            return clamp_scroll(y, self.content_h(), body);
        };
        let mut scroll = scroll.max(0);
        let h = self.item_h(item);
        if y < scroll {
            scroll = y;
        } else if y.saturating_add(h) > scroll.saturating_add(body.max(0)) {
            scroll = y.saturating_add(h).saturating_sub(body.max(0));
        }
        clamp_scroll(scroll, self.content_h(), body)
    }

    /// Item indexes whose cells intersect `[y0, y1)` in content space. Collapsed bands are skipped.
    pub(crate) fn items_in_y(&self, y0: i32, y1: i32) -> Vec<usize> {
        if y1 <= y0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (index, band) in self.bands.iter().enumerate() {
            let top = self.icon[index];
            let bottom = self.icon[index + 1];
            if bottom <= y0 || top >= y1 || band.collapsed {
                continue;
            }
            let grid_top = top.saturating_add(self.group_h);
            if grid_top >= y1 || self.cell_h <= 0 || self.columns == 0 {
                continue;
            }
            let (first, last) = if self.row_y.get(index).is_some_and(|tops| tops.len() > 1) {
                let local0 = if y0 <= grid_top { 0 } else { y0 - grid_top };
                let local1 = y1.min(bottom).saturating_sub(grid_top).saturating_sub(1);
                if local1 < 0 {
                    continue;
                }
                let first = self.row_index_at(index, local0).unwrap_or(0);
                let last = self.row_index_at(index, local1.max(0)).unwrap_or(0);
                (first, last)
            } else {
                let first = if y0 <= grid_top { 0 } else { ((y0 - grid_top) / self.cell_h) as usize };
                let last_y = y1.min(bottom).saturating_sub(1);
                if last_y < grid_top {
                    continue;
                }
                (first, ((last_y - grid_top) / self.cell_h) as usize)
            };
            let start = band.item_start as usize + first.saturating_mul(self.columns);
            let end = band.item_start as usize + (last + 1).saturating_mul(self.columns);
            let end = end.min((band.item_start + band.item_len) as usize);
            let start = start.min(end);
            out.extend(start..end);
        }
        out
    }

    /// Details rows are uniform, so the window is a visual-row range. Collapsed bands contribute no items.
    pub(crate) fn detail_items(&self, top: usize, page: usize) -> (Vec<usize>, Vec<usize>) {
        let page = page.max(1);
        let visible_end = top.saturating_add(page);
        let start = top.saturating_sub(page);
        let end = visible_end.saturating_add(page).min(self.detail_len());
        let mut visible = Vec::new();
        let mut prefetch = Vec::new();
        for visual in start..end {
            if let Place::Item(index) = self.place_details(visual) {
                if visual >= top && visual < visible_end {
                    visible.push(index);
                }
                prefetch.push(index);
            }
        }
        (visible, prefetch)
    }

    pub(crate) fn prefetch_items(&self, scroll: i32, body: i32) -> (Vec<usize>, Vec<usize>) {
        let body = body.max(0);
        let visible = self.items_in_y(scroll, scroll.saturating_add(body));
        let prefetch = self.items_in_y(scroll.saturating_sub(body), scroll.saturating_add(body.saturating_mul(2)));
        (visible, prefetch)
    }

    fn band_of_item(&self, item: usize) -> Option<usize> {
        let mut lo = 0usize;
        let mut hi = self.bands.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let start = self.bands[mid].item_start as usize;
            let end = start + self.bands[mid].item_len as usize;
            if item < start {
                hi = mid;
            } else if item >= end {
                lo = mid + 1;
            } else {
                return Some(mid);
            }
        }
        None
    }

    fn band_at_detail(&self, visual: usize) -> Option<usize> {
        if self.detail.len() < 2 || visual >= self.detail_len() {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = self.bands.len();
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if (self.detail[mid] as usize) <= visual { lo = mid } else { hi = mid }
        }
        (self.detail[lo] as usize <= visual).then_some(lo)
    }

    fn band_at_icon(&self, content_y: i32) -> Option<usize> {
        if self.icon.len() < 2 || content_y < 0 || content_y >= self.content_h() {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = self.bands.len();
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.icon[mid] <= content_y { lo = mid } else { hi = mid }
        }
        (self.icon[lo] <= content_y).then_some(lo)
    }
}

pub(crate) fn clamp_scroll(y: i32, content: i32, body: i32) -> i32 {
    let max = (content - body).max(0);
    y.clamp(0, max)
}

/// Build groups from `order`. `key_of` is called once per item. `label_of` once per distinct type token.
pub(crate) fn partition(order: &[u32], spec: GroupSpec, mut key_of: impl FnMut(u32) -> SlotKey, mut label_of: impl FnMut(u32) -> String) -> (Vec<u32>, Vec<Band>) {
    if !spec.grouped() || order.is_empty() {
        return (order.to_vec(), Vec::new());
    }
    partition_into(order, spec, &mut key_of, &mut label_of)
}

fn partition_into(order: &[u32], spec: GroupSpec, key_of: &mut impl FnMut(u32) -> SlotKey, label_of: &mut impl FnMut(u32) -> String) -> (Vec<u32>, Vec<Band>) {
    let mut map: HashMap<SlotKey, Vec<u32>> = HashMap::new();
    let mut order_keys = Vec::new();
    for &index in order {
        let key = key_of(index);
        if !map.contains_key(&key) {
            order_keys.push(key);
        }
        map.entry(key).or_default().push(index);
    }
    let mut described: Vec<(i32, String, String, Vec<u32>)> = Vec::with_capacity(order_keys.len());
    for key in order_keys {
        let items = map.remove(&key).unwrap_or_default();
        let (id, name, rank) = match key {
            SlotKey::Type(token) => {
                let name = label_of(token);
                let shown = if name.is_empty() { crate::tr(crate::Key::GroupUnspecified).to_string() } else { name };
                (format!("type:{token}"), shown, 0)
            }
            SlotKey::Name(bucket) => (bucket.id(), bucket.label(), bucket.rank()),
            SlotKey::Date(bucket) => (bucket.id().to_string(), bucket.label(), bucket.rank()),
            SlotKey::Size(bucket) => (bucket.id().to_string(), bucket.label(), bucket.rank()),
        };
        described.push((rank, id, name, items));
    }
    if matches!(spec.key, GroupKey::Type) {
        described.sort_by(|a, b| a.2.to_lowercase().cmp(&b.2.to_lowercase()).then(a.1.cmp(&b.1)));
    } else {
        described.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    if spec.dir == GroupDir::Desc {
        described.reverse();
    }
    let mut items = Vec::with_capacity(order.len());
    let mut bands = Vec::with_capacity(described.len());
    for (rank, id, name, group_items) in described {
        let item_start = items.len() as u32;
        let item_len = group_items.len() as u32;
        items.extend(group_items);
        bands.push(Band { id, name, count: item_len, item_start, item_len, collapsed: false, rank });
    }
    (items, bands)
}

pub(crate) fn layout(spec: GroupSpec, mut bands: Vec<Band>, collapsed: &HashSet<String>, columns: usize, cell_w: i32, cell_h: i32, group_h: i32) -> Flow {
    let columns = columns.max(1);
    let cell_h = cell_h.max(1);
    let cell_w = cell_w.max(1);
    let group_h = group_h.max(1);
    for band in &mut bands {
        band.collapsed = is_collapsed(collapsed, spec.key, &band.id);
    }
    let mut detail = Vec::with_capacity(bands.len() + 1);
    let mut icon = Vec::with_capacity(bands.len() + 1);
    let mut rows = 0u32;
    let mut y = 0i32;
    detail.push(0);
    icon.push(0);
    for band in &bands {
        rows = rows.saturating_add(1);
        y = y.saturating_add(group_h);
        if !band.collapsed {
            rows = rows.saturating_add(band.item_len);
            let grid_rows = (band.item_len as usize).div_ceil(columns) as i32;
            y = y.saturating_add(grid_rows.saturating_mul(cell_h));
        }
        detail.push(rows);
        icon.push(y);
    }
    Flow { bands, detail, icon, columns, cell_w, cell_h, group_h, origin_x: 0, row_y: Vec::new(), built: 0 }
}

/// Replace uniform icon rows with the flat grid's short/tall step.
/// `lines` is indexed like the grouped item vector. A row is tall when any
/// name in it wraps. Details lists leave `row_y` empty.
pub(crate) fn assign_icon_rows(flow: &mut Flow, short_h: i32, tall_h: i32, lines: &[u8]) {
    let short_h = short_h.max(1);
    let tall_h = tall_h.max(short_h);
    let columns = flow.columns.max(1);
    let mut icon = Vec::with_capacity(flow.bands.len() + 1);
    let mut row_y = Vec::with_capacity(flow.bands.len());
    let mut y = 0i32;
    icon.push(0);
    for band in &flow.bands {
        y = y.saturating_add(flow.group_h);
        let mut tops = vec![0i32];
        if !band.collapsed && band.item_len > 0 {
            let rows = (band.item_len as usize).div_ceil(columns);
            let mut at = 0i32;
            for row in 0..rows {
                let mut row_lines = 1u8;
                for col in 0..columns {
                    let off = row * columns + col;
                    if off >= band.item_len as usize {
                        break;
                    }
                    let index = band.item_start as usize + off;
                    row_lines = row_lines.max(lines.get(index).copied().unwrap_or(1));
                }
                at = at.saturating_add(super::grid::row_height_for(short_h, tall_h, row_lines));
                tops.push(at);
            }
            y = y.saturating_add(at);
        }
        row_y.push(tops);
        icon.push(y);
    }
    flow.icon = icon;
    flow.row_y = row_y;
    flow.cell_h = tall_h;
}

/// Pixel shift for an icon-view scroll. `dy` follows the details blit: positive
/// moves existing pixels up. `None` means the overlap is too small to copy.
pub(crate) struct Shift {
    pub dy: i32,
    pub exposed: PxRect,
    /// Strips the copy does not fully contain, in client coordinates.
    pub partials: Vec<PxRect>,
}

pub(crate) fn icon_shift(flow: &Flow, old_y: i32, new_y: i32, body_h: i32, client_w: i32, inflate: i32) -> Option<Shift> {
    if body_h <= 0 || client_w <= 0 || !flow.uniform_icons() {
        return None;
    }
    let dy = new_y.saturating_sub(old_y);
    if dy == 0 {
        return None;
    }
    let shift = dy.abs();
    let min_keep = flow.group_h.min(flow.cell_h).max(1);
    if shift >= body_h || body_h - shift < min_keep {
        return None;
    }
    let extra = inflate.max(0);
    let (top, bottom) = if dy > 0 {
        let top = body_h.saturating_sub(shift).saturating_sub(extra);
        (top, body_h)
    } else {
        (0, shift.saturating_add(extra).min(body_h))
    };
    let exposed = PxRect { left: extra.saturating_neg(), top: top.max(0), right: client_w.saturating_add(extra), bottom };
    let partials = partial_strips(flow, old_y, new_y, body_h, client_w, extra);
    Some(Shift { dy, exposed, partials })
}

fn partial_strips(flow: &Flow, old_y: i32, new_y: i32, body_h: i32, client_w: i32, inflate: i32) -> Vec<PxRect> {
    let old_bottom = old_y.saturating_add(body_h);
    let new_top = new_y;
    let new_bottom = new_y.saturating_add(body_h);
    let mut out = Vec::new();
    for (index, band) in flow.bands.iter().enumerate() {
        let band_top = flow.icon[index];
        let band_bottom = flow.icon[index + 1];
        if band_bottom <= new_top.min(old_y) || band_top >= new_bottom.max(old_bottom) {
            continue;
        }
        push_partial(&mut out, band_top, band_top.saturating_add(flow.group_h), old_y, old_bottom, new_y, client_w, inflate);
        if band.collapsed || flow.cell_h <= 0 {
            continue;
        }
        let grid = band_top.saturating_add(flow.group_h);
        let rows = (band.item_len as usize).div_ceil(flow.columns.max(1));
        if rows == 0 {
            continue;
        }
        // Only the cell rows that meet this scroll. The index is the prefix, not a walk of the group.
        let first = if new_top <= grid { 0 } else { ((new_top - grid) / flow.cell_h).max(0) as usize };
        let last_y = new_bottom.saturating_sub(1);
        if last_y < grid {
            continue;
        }
        let last = ((last_y - grid) / flow.cell_h) as usize;
        for row in first..=last.min(rows - 1) {
            let top = grid.saturating_add(row as i32 * flow.cell_h);
            push_partial(&mut out, top, top.saturating_add(flow.cell_h), old_y, old_bottom, new_y, client_w, inflate);
        }
    }
    out
}

fn push_partial(out: &mut Vec<PxRect>, top: i32, bottom: i32, old_y: i32, old_bottom: i32, new_y: i32, client_w: i32, inflate: i32) {
    let fully = top >= old_y && bottom <= old_bottom;
    if fully || bottom <= top {
        return;
    }
    let client_top = top.saturating_sub(new_y).saturating_sub(inflate);
    let client_bottom = bottom.saturating_sub(new_y).saturating_add(inflate);
    if client_bottom <= 0 {
        return;
    }
    out.push(PxRect {
        left: inflate.saturating_neg(),
        top: client_top.max(0),
        right: client_w.saturating_add(inflate),
        bottom: client_bottom,
    });
}

pub(crate) fn local_now() -> Civil {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Civil::ymd(st.wYear as i32, st.wMonth as u8, st.wDay as u8)
}

pub(crate) fn civil_from_filetime(filetime: u64) -> Option<Civil> {
    if filetime == 0 {
        return None;
    }
    let ft = FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 };
    let mut local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    unsafe {
        if FileTimeToLocalFileTime(&ft, &mut local).is_err() || FileTimeToSystemTime(&local, &mut st).is_err() {
            return None;
        }
    }
    Some(Civil::ymd(st.wYear as i32, st.wMonth as u8, st.wDay as u8))
}

/// Locale first day of week as 0 = Sunday … 6 = Saturday.
pub(crate) fn locale_week_start() -> u8 {
    let mut buf = [0u16; 8];
    let n = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    if n <= 1 {
        return 0;
    }
    let text = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
    // Windows: 0 = Monday … 6 = Sunday.
    let monday_based: i32 = text.trim().parse().unwrap_or(6);
    ((monday_based + 1).rem_euclid(7)) as u8
}

fn days_from_civil(mut y: i32, m: u32, d: u32) -> i32 {
    y -= i32::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i32 - 719468
}

fn civil_from_days(days: i32) -> Civil {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i32 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    Civil::ymd(y, m as u8, d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(key: GroupKey, dir: GroupDir) -> GroupSpec {
        GroupSpec { key, dir }
    }

    #[test]
    fn civil_round_trip_and_known_weekdays() {
        assert_eq!(Civil::ymd(1970, 1, 1).weekday(), 4, "Thursday");
        assert_eq!(Civil::ymd(2026, 1, 1).weekday(), 4, "Thursday");
        assert_eq!(Civil::ymd(2026, 1, 7).weekday(), 3, "Wednesday");
        for year in [1969, 1970, 1999, 2000, 2024, 2026, 2100] {
            for month in 1..=12 {
                for day in [1u8, 15, 28] {
                    let civil = Civil::ymd(year, month, day);
                    assert_eq!(Civil::from_days(civil.to_days()), civil, "{civil:?}");
                }
            }
        }
        assert_eq!(Civil::ymd(2026, 3, 1).add_days(-1), Civil::ymd(2026, 2, 28));
        assert_eq!(Civil::ymd(2024, 3, 1).add_days(-1), Civil::ymd(2024, 2, 29));
        assert_eq!(start_of_week(Civil::ymd(2026, 1, 7), 1), Civil::ymd(2026, 1, 5));
        assert_eq!(start_of_week(Civil::ymd(2026, 1, 7), 0), Civil::ymd(2026, 1, 4));
    }

    #[test]
    fn date_buckets_around_week_month_and_year_edges() {
        // Wednesday 7 Jan 2026. Week starts Monday (5 Jan). 1 Jan 2026 is a Thursday.
        let now = Civil::ymd(2026, 1, 7);
        let monday = 1u8;
        let bucket = |y, m, d| date_bucket(Civil::ymd(y, m, d), now, monday);
        assert_eq!(bucket(2026, 1, 7), DateBucket::Today);
        assert_eq!(bucket(2026, 1, 8), DateBucket::Today, "future shares Today");
        assert_eq!(bucket(2026, 1, 6), DateBucket::Yesterday);
        assert_eq!(bucket(2026, 1, 5), DateBucket::EarlierWeek);
        assert_eq!(bucket(2026, 1, 4), DateBucket::LastWeek);
        assert_eq!(bucket(2025, 12, 29), DateBucket::LastWeek);
        assert_eq!(bucket(2025, 12, 28), DateBucket::LastMonth);
        assert_eq!(bucket(2025, 12, 1), DateBucket::LastMonth);
        assert_eq!(bucket(2025, 11, 30), DateBucket::LongAgo);
        // Nothing in January is "earlier this month": the 5th is this week, the 6th is yesterday.
        assert_ne!(bucket(2026, 1, 5), DateBucket::EarlierMonth);

        // Thursday 1 Jan 2026. Week starts Monday 29 Dec 2025.
        let jan1 = Civil::ymd(2026, 1, 1);
        let bucket = |y, m, d| date_bucket(Civil::ymd(y, m, d), jan1, monday);
        assert_eq!(bucket(2026, 1, 1), DateBucket::Today);
        assert_eq!(bucket(2025, 12, 31), DateBucket::Yesterday);
        assert_eq!(bucket(2025, 12, 30), DateBucket::EarlierWeek);
        assert_eq!(bucket(2025, 12, 29), DateBucket::EarlierWeek);
        assert_eq!(bucket(2025, 12, 28), DateBucket::LastWeek);
        assert_eq!(bucket(2025, 12, 22), DateBucket::LastWeek);
        assert_eq!(bucket(2025, 12, 21), DateBucket::LastMonth);
        assert_eq!(bucket(2025, 11, 30), DateBucket::LongAgo);

        // Sunday 1 Mar 2026. Week starts Sunday, so yesterday is last week except the Yesterday bucket wins.
        assert_eq!(Civil::ymd(2026, 3, 1).weekday(), 0);
        let march = Civil::ymd(2026, 3, 1);
        let sunday = 0u8;
        let bucket = |y, m, d| date_bucket(Civil::ymd(y, m, d), march, sunday);
        assert_eq!(bucket(2026, 3, 1), DateBucket::Today);
        assert_eq!(bucket(2026, 2, 28), DateBucket::Yesterday);
        assert_eq!(bucket(2026, 2, 22), DateBucket::LastWeek);
        assert_eq!(bucket(2026, 2, 21), DateBucket::LastMonth);
        assert_eq!(bucket(2026, 1, 15), DateBucket::EarlierYear);
        assert_eq!(bucket(2025, 12, 31), DateBucket::LongAgo);

        // Wednesday 15 Apr 2026, week starts Monday 13 Apr.
        // March is last month. January and February, and 1 Apr through 5 Apr, are earlier this year
        // except 6-12 Apr (last week) and 13-14 Apr (this week / yesterday).
        let april = Civil::ymd(2026, 4, 15);
        assert_eq!(april.weekday(), 3);
        let bucket = |m, d| date_bucket(Civil::ymd(2026, m, d), april, monday);
        assert_eq!(bucket(4, 15), DateBucket::Today);
        assert_eq!(bucket(4, 14), DateBucket::Yesterday);
        assert_eq!(bucket(4, 13), DateBucket::EarlierWeek);
        assert_eq!(bucket(4, 12), DateBucket::LastWeek);
        assert_eq!(bucket(4, 6), DateBucket::LastWeek);
        assert_eq!(bucket(4, 5), DateBucket::EarlierMonth);
        assert_eq!(bucket(4, 1), DateBucket::EarlierMonth);
        assert_eq!(bucket(3, 31), DateBucket::LastMonth);
        assert_eq!(bucket(3, 1), DateBucket::LastMonth);
        assert_eq!(bucket(2, 28), DateBucket::EarlierYear);
        assert_eq!(bucket(1, 1), DateBucket::EarlierYear);
        assert_eq!(date_bucket(Civil::ymd(2025, 12, 31), april, monday), DateBucket::LongAgo);
    }

    #[test]
    fn size_buckets_sit_on_the_explorer_thresholds() {
        assert_eq!(size_bucket(0, true), SizeBucket::Unspecified);
        assert_eq!(size_bucket(HUGE_MAX, true), SizeBucket::Unspecified);
        assert_eq!(size_bucket(0, false), SizeBucket::Empty);
        assert_eq!(size_bucket(1, false), SizeBucket::Tiny);
        assert_eq!(size_bucket(TINY_MAX, false), SizeBucket::Tiny);
        assert_eq!(size_bucket(TINY_MAX + 1, false), SizeBucket::Small);
        assert_eq!(size_bucket(SMALL_MAX, false), SizeBucket::Small);
        assert_eq!(size_bucket(SMALL_MAX + 1, false), SizeBucket::Medium);
        assert_eq!(size_bucket(MEDIUM_MAX, false), SizeBucket::Medium);
        assert_eq!(size_bucket(MEDIUM_MAX + 1, false), SizeBucket::Large);
        assert_eq!(size_bucket(LARGE_MAX, false), SizeBucket::Large);
        assert_eq!(size_bucket(LARGE_MAX + 1, false), SizeBucket::Huge);
        assert_eq!(size_bucket(HUGE_MAX, false), SizeBucket::Huge);
        assert_eq!(size_bucket(HUGE_MAX + 1, false), SizeBucket::Gigantic);
    }

    #[test]
    fn name_buckets_cover_latin_digits_hangul_and_kana() {
        assert_eq!(name_bucket('A'), NameBucket::Ah);
        assert_eq!(name_bucket('h'), NameBucket::Ah);
        assert_eq!(name_bucket('I'), NameBucket::Ip);
        assert_eq!(name_bucket('p'), NameBucket::Ip);
        assert_eq!(name_bucket('Q'), NameBucket::Qz);
        assert_eq!(name_bucket('z'), NameBucket::Qz);
        assert_eq!(name_bucket('0'), NameBucket::Digit);
        assert_eq!(name_bucket('9'), NameBucket::Digit);
        assert_eq!(name_bucket('\u{FF11}'), NameBucket::Digit);
        assert_eq!(name_bucket('É'), NameBucket::Ah);
        assert_eq!(name_bucket('#'), NameBucket::Other);
        assert_eq!(name_bucket('가'), NameBucket::Ko(0));
        assert_eq!(name_bucket('나'), NameBucket::Ko(2));
        assert_eq!(name_bucket('한'), NameBucket::Ko(18));
        assert_eq!(name_bucket('ㄱ'), NameBucket::Ko(0));
        assert_eq!(name_bucket('あ'), NameBucket::Ja(0));
        assert_eq!(name_bucket('カ'), NameBucket::Ja(1));
        assert_eq!(name_bucket('\u{FF71}'), NameBucket::Ja(0));
        assert_eq!(name_bucket('ん'), NameBucket::Ja(9));
        assert_eq!(name_bucket('漢'), NameBucket::Cjk);
        assert_eq!(name_bucket('я'), NameBucket::Other);
        assert_eq!(first_char(&[0xD55C, 0xAE00]), Some('한'));
    }

    #[test]
    fn grouped_index_keeps_the_in_group_order_and_flips_groups() {
        // Names already sorted: alpha.txt, mid.txt, zed.txt, notes.bin.
        // Types: txt, txt, txt, bin. Inside txt the name order must survive.
        let order = [0u32, 1, 2, 3];
        let keys = [
            SlotKey::Type(1),
            SlotKey::Type(1),
            SlotKey::Type(1),
            SlotKey::Type(2),
        ];
        let labels = |token: u32| if token == 1 { "Text".into() } else { "Bin".into() };
        let (items, bands) = partition(&order, spec(GroupKey::Type, GroupDir::Asc), |index| keys[index as usize], labels);
        assert_eq!(bands.iter().map(|band| band.name.as_str()).collect::<Vec<_>>(), ["Bin", "Text"]);
        assert_eq!(items, vec![3, 0, 1, 2]);
        let (items, bands) = partition(&order, spec(GroupKey::Type, GroupDir::Desc), |index| keys[index as usize], labels);
        assert_eq!(bands.iter().map(|band| band.name.as_str()).collect::<Vec<_>>(), ["Text", "Bin"]);
        assert_eq!(items, vec![0, 1, 2, 3]);

        let names = [SlotKey::Name(NameBucket::Qz), SlotKey::Name(NameBucket::Ah), SlotKey::Name(NameBucket::Digit), SlotKey::Name(NameBucket::Ah)];
        let (items, bands) = partition(&[0, 1, 2, 3], spec(GroupKey::Name, GroupDir::Asc), |index| names[index as usize], |_| String::new());
        assert_eq!(bands.iter().map(|band| band.id.as_str()).collect::<Vec<_>>(), ["name:digit", "name:ah", "name:qz"]);
        assert_eq!(items, vec![2, 1, 3, 0], "A-H keeps the incoming order");
        let (_, desc) = partition(&[0, 1, 2, 3], spec(GroupKey::Name, GroupDir::Desc), |index| names[index as usize], |_| String::new());
        assert_eq!(desc.iter().map(|band| band.id.as_str()).collect::<Vec<_>>(), ["name:qz", "name:ah", "name:digit"]);
    }

    fn sample_flow(collapsed_text: bool) -> Flow {
        let bands = vec![
            Band { id: "date:today".into(), name: "Today".into(), count: 3, item_start: 0, item_len: 3, collapsed: false, rank: 0 },
            Band { id: "date:yesterday".into(), name: "Yesterday".into(), count: 2, item_start: 3, item_len: 2, collapsed: false, rank: 1 },
        ];
        let mut collapsed = HashSet::new();
        if collapsed_text {
            collapsed.insert(collapse_token(GroupKey::Date, "date:yesterday"));
        }
        layout(spec(GroupKey::Date, GroupDir::Asc), bands, &collapsed, 4, 100, 40, 32)
    }

    #[test]
    fn detail_and_icon_layout_map_rows_cells_and_collapsed_groups() {
        let flow = sample_flow(false);
        // Headers plus items: 1+3+1+2 = 7 visual rows.
        assert_eq!(flow.detail_len(), 7);
        assert_eq!(flow.place_details(0), Place::Header(0));
        assert_eq!(flow.place_details(1), Place::Item(0));
        assert_eq!(flow.place_details(3), Place::Item(2));
        assert_eq!(flow.place_details(4), Place::Header(1));
        assert_eq!(flow.place_details(6), Place::Item(4));
        assert_eq!(flow.detail_row_of_item(3), Some(5));
        // Details: 61 px headers, 40 px item rows.
        let (row_h, group_h) = (40, 61);
        assert_eq!(flow.detail_hit(28 + group_h + 1, 28, row_h, 0), Place::Item(0));
        assert_eq!(flow.detail_hit(28 + group_h + 3 * row_h + 1, 28, row_h, 0), Place::Header(1));
        // Scrolled so visual row 4 is the first row under the column header.
        assert_eq!(flow.detail_hit(28 + 1, 28, row_h, 4), Place::Header(1));

        // 4 columns, 3 items -> one cell row under a 32 px header. Second group: header + one row.
        assert_eq!(flow.content_h(), 32 + 40 + 32 + 40);
        assert_eq!(flow.icon_hit(10, 4, 0), Place::Header(0));
        assert_eq!(flow.icon_hit(10, 32 + 4, 0), Place::Item(0));
        assert_eq!(flow.icon_hit(210, 32 + 4, 0), Place::Item(2));
        assert_eq!(flow.icon_hit(10, 32 + 40 + 4, 0), Place::Header(1));
        assert_eq!(flow.item_origin(4), Some((100, 32 + 40 + 32)));
        let visible = flow.items_in_y(0, 32 + 40);
        assert_eq!(visible, vec![0, 1, 2]);
        let (on_screen, prefetch) = flow.prefetch_items(0, 32 + 40);
        assert_eq!(on_screen, vec![0, 1, 2]);
        assert!(prefetch.len() >= on_screen.len());

        let collapsed = sample_flow(true);
        assert_eq!(collapsed.detail_len(), 5, "yesterday is only its header");
        assert_eq!(collapsed.place_details(4), Place::Header(1));
        assert!(collapsed.item_origin(3).is_none());
        assert!(collapsed.items_in_y(0, 10_000).iter().all(|&item| item < 3));
        assert_eq!(collapsed.detail_row_of_item(3), Some(4), "a collapsed item points at its header");
        assert_eq!(header_text("오늘", 12), "오늘 (12)");
    }

    #[test]
    fn details_group_headers_are_taller_than_rows() {
        let flow = sample_flow(false);
        let (r, g) = (21, 32);
        // sample_flow layout: header, items..., header, items... check against detail_len
        assert_eq!(flow.detail_px_top(0, r, g), 0);
        assert_eq!(flow.detail_px_h(0, r, g), g);
        let h1 = flow.detail_header(1).unwrap();
        // header 0 then its items then header 1
        assert_eq!(flow.detail_px_top(1, r, g), g);
        assert_eq!(flow.detail_px_top(h1, r, g), g + (h1 as i32 - 1) * r);
        assert_eq!(flow.detail_content_px(r, g), 2 * g + (flow.detail_len() as i32 - 2) * r);
        // hit: inside header 0, inside first item, inside header 1
        assert_eq!(flow.detail_hit(28 + 31, 28, r, 0), Place::Header(0));
        assert_eq!(flow.detail_hit(28 + 32, 28, r, 0), Place::Item(0));
        assert_eq!(flow.detail_hit(28 + g + (h1 as i32 - 1) * r + 5, 28, r, 0), Place::Header(1));
        // scrolled so header 1 is the top row
        assert_eq!(flow.detail_hit(28 + 5, 28, r, h1), Place::Header(1));
        assert_eq!(flow.detail_screen_y(h1 + 1, h1, 28, r, g), 28 + g);
        let body = 100;
        let max_top = flow.detail_max_top(body, r, g);
        assert!(flow.detail_content_px(r, g) - flow.detail_px_top(max_top, r, g) <= body);
        assert!(max_top == 0 || flow.detail_content_px(r, g) - flow.detail_px_top(max_top - 1, r, g) > body);
        let last = flow.detail_len() - 1;
        let t = flow.detail_reveal(last, 0, body, r, g);
        assert!(flow.detail_px_top(last, r, g) + r - flow.detail_px_top(t, r, g) <= body);
        assert_eq!(flow.detail_reveal(0, t, body, r, g), 0);
    }

    #[test]
    fn collapse_state_survives_a_resort_and_is_independent_of_mode() {
        let mut collapsed = HashSet::new();
        assert!(toggle_collapsed(&mut collapsed, GroupKey::Type, "type:7"));
        assert!(is_collapsed(&collapsed, GroupKey::Type, "type:7"));
        let order = [0u32, 1, 2];
        let keys = [SlotKey::Type(7), SlotKey::Type(3), SlotKey::Type(7)];
        let label = |token: u32| if token == 7 { "Zip".into() } else { "Text".into() };
        let (_, bands) = partition(&order, spec(GroupKey::Type, GroupDir::Asc), |index| keys[index as usize], label);
        let details = layout(spec(GroupKey::Type, GroupDir::Asc), bands.clone(), &collapsed, 1, 28, 28, 32);
        let icons = layout(spec(GroupKey::Type, GroupDir::Asc), bands, &collapsed, 4, 144, 160, 32);
        assert!(details.bands.iter().any(|band| band.id == "type:7" && band.collapsed));
        assert!(icons.bands.iter().any(|band| band.id == "type:7" && band.collapsed));
        assert!(details.bands.iter().any(|band| band.id == "type:3" && !band.collapsed));

        // Re-sort puts the text file first. The zip band stays collapsed.
        let keys = [SlotKey::Type(3), SlotKey::Type(7), SlotKey::Type(7)];
        let (_, bands) = partition(&[0, 1, 2], spec(GroupKey::Type, GroupDir::Desc), |index| keys[index as usize], label);
        let again = layout(spec(GroupKey::Type, GroupDir::Desc), bands, &collapsed, 8, 96, 104, 32);
        let zip = again.bands.iter().find(|band| band.id == "type:7").unwrap();
        assert!(zip.collapsed);
        assert_eq!(zip.item_len, 2);
        assert!(!is_collapsed(&collapsed, GroupKey::Name, "type:7"));
    }

    #[test]
    fn grouped_icons_use_the_same_left_margin_as_the_flat_grid() {
        let bands = vec![Band { id: "type:1".into(), name: "Text".into(), count: 3, item_start: 0, item_len: 3, collapsed: false, rank: 0 }];
        let mut flow = layout(spec(GroupKey::Type, GroupDir::Asc), bands, &HashSet::new(), 4, 86, 114, 32);
        assert_eq!(flow.item_origin(0), Some((0, 32)));
        assert_eq!(flow.icon_hit(10, 32 + 10, 0), Place::Item(0));
        flow.origin_x = 14;
        assert_eq!(flow.item_origin(1), Some((14 + 86, 32)));
        assert_eq!(flow.icon_hit(13, 32 + 10, 0), Place::Miss);
        assert_eq!(flow.icon_hit(14, 32 + 10, 0), Place::Item(0));
        assert_eq!(flow.icon_hit(14 + 86, 32 + 10, 0), Place::Item(1));
        // The header still spans the full width, including the margin.
        assert_eq!(flow.icon_hit(2, 4, 0), Place::Header(0));
    }

    #[test]
    fn an_icon_scroll_inside_a_group_can_blit() {
        let mut bands = Vec::new();
        bands.push(Band { id: "type:1".into(), name: "Text".into(), count: 40, item_start: 0, item_len: 40, collapsed: false, rank: 0 });
        let flow = layout(spec(GroupKey::Type, GroupDir::Asc), bands, &HashSet::new(), 4, 144, 160, 32);
        let body = 800;
        let shift = icon_shift(&flow, 0, 160 * 3, body, 900, 2).expect("three cell rows stay aligned");
        assert_eq!(shift.dy, 480);
        assert!(shift.exposed.bottom > shift.exposed.top);
        assert!(icon_shift(&flow, 0, body, body, 900, 2).is_none(), "a jump that keeps nothing is not a blit");
    }

    #[test]
    fn group_text_round_trips_the_shell_property() {
        let name = spec(GroupKey::Name, GroupDir::Asc);
        assert_eq!(from_group_text(&to_group_text(name)), name);
        let date = spec(GroupKey::Date, GroupDir::Desc);
        assert_eq!(from_group_text(&to_group_text(date)), date);
        assert_eq!(from_group_text(""), GroupSpec::default());
        assert_eq!(parse_spec("size-desc"), Some(spec(GroupKey::Size, GroupDir::Desc)));
        assert_eq!(parse_spec("date-modified"), Some(spec(GroupKey::Date, GroupDir::Asc)));
        assert_eq!(parse_spec("none"), Some(spec(GroupKey::None, GroupDir::Asc)));
    }

    #[test]
    fn grouped_icon_rows_use_the_short_pitch_until_a_name_wraps() {
        let bands = vec![Band { id: "a".into(), name: "A".into(), count: 6, item_start: 0, item_len: 6, collapsed: false, rank: 0 }];
        let mut flow = layout(spec(GroupKey::Name, GroupDir::Asc), bands, &HashSet::new(), 3, 86, 114, 32);
        // Row 0 fits. Item 3 wraps, so row 1 is the tall step.
        assign_icon_rows(&mut flow, 69, 114, &[1, 1, 1, 4, 1, 1]);
        assert_eq!(flow.item_origin(0), Some((0, 32)));
        assert_eq!(flow.item_h(0), 69);
        assert_eq!(flow.item_origin(3), Some((0, 32 + 69)));
        assert_eq!(flow.item_h(3), 114);
        assert_eq!(flow.item_origin(4), Some((86, 32 + 69)));
        assert_eq!(flow.content_h(), 32 + 69 + 114);
        assert_eq!(flow.icon_hit(10, 32 + 4, 0), Place::Item(0));
        assert_eq!(flow.icon_hit(10, 32 + 69 + 4, 0), Place::Item(3));
        assert_eq!(flow.icon_hit(86 + 4, 32 + 69 + 4, 0), Place::Item(4));
        assert!(flow.icon_hit(10, 32 + 69 + 114 + 4, 0) != Place::Item(3));
        assert!(!flow.uniform_icons());
        assert_eq!(flow.items_in_y(32, 32 + 69), vec![0, 1, 2]);
        assert_eq!(flow.items_in_y(32 + 69, 32 + 69 + 114), vec![3, 4, 5]);
        // A uniform group still blits. A mixed one does not.
        assert!(icon_shift(&flow, 0, 40, 400, 300, 2).is_none());
    }
}
