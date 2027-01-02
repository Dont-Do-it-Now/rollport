use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use serde::{Deserialize, Serialize};

use crate::{
    library::{Key, key, new},
    phone::extension,
};

/// One attached device, as far as we can see it.
#[derive(Serialize, Clone, PartialEq)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Device {
    Ready {
        udid: String,
        name: String,
        version: String,
    },
    Waiting {
        udid: String,
        need: Need,
    },
}

/// What a person must do before a phone will talk to us. The window gives one
/// instruction for each, so it never guesses one from the wording of an error.
#[derive(Serialize, Clone, PartialEq)]
#[serde(
    tag = "need",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Need {
    /// The Trust prompt is on the phone and nobody has answered it.
    Trust,
    /// The phone is locked, so it cannot show the Trust prompt.
    Unlock,
    /// Trust was refused. The phone asks again only after a replug.
    Replug,
    /// Something no tap on the phone can answer.
    Failed { reason: String },
}

impl From<String> for Need {
    fn from(reason: String) -> Self {
        Need::Failed { reason }
    }
}

impl Device {
    pub fn udid(&self) -> &str {
        match self {
            Device::Ready { udid, .. } | Device::Waiting { udid, .. } => udid,
        }
    }
}

/// What usbmuxd is telling us. On Windows, missing means no Apple drivers.
pub enum Devices {
    Listed(Vec<Device>),
    Unavailable { reason: String },
}

/// Files to import, and what they are, so the window can say photos and
/// videos rather than files. A Live Photo's clip is neither: it is counted
/// apart, so the three add up to the files that will be copied.
#[derive(Serialize, Clone, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub files: usize,
    /// What they weigh, so the room left on the disk is answered against what
    /// will actually be fetched.
    pub bytes: u64,
    pub videos: usize,
    pub clips: usize,
    pub kinds: MediaCounts,
    /// The newest few, by path on the phone, newest first: what the window
    /// shows as prints. A Live Photo's clip is never one; its still is.
    pub newest: Vec<String>,
}

/// How many prints the window fans out.
const PRINTS: usize = 3;

impl Batch {
    pub fn of<'a>(media: impl IntoIterator<Item = &'a Media>) -> Batch {
        let mut batch = Batch::default();
        let mut newest: Vec<&Media> = Vec::new();

        for file in media {
            batch.files += 1;
            batch.bytes += file.size;
            batch.videos += usize::from(file.is_video() && !file.is_live_video());
            batch.clips += usize::from(file.is_live_video());
            batch.kinds.add(file);

            if !file.is_live_video() {
                newest.push(file);
                newest.sort_by_key(|file| std::cmp::Reverse(file.mtime));
                newest.truncate(PRINTS);
            }
        }

        batch.newest = newest.into_iter().map(|file| file.path.clone()).collect();
        batch
    }
}

/// One file on the phone, as the scan found it.
#[derive(Clone)]
pub struct Media {
    pub path: String,
    pub size: u64,
    pub mtime: chrono::NaiveDateTime,
    /// A Live Photo's clip: when its still was taken. The two halves rarely
    /// share a second, and a pair is only a pair to other apps while the
    /// names match, so the clip is named and dated with its still.
    pub still: Option<chrono::NaiveDateTime>,
    pub classification: MediaClassification,
    pub metadata: MediaMetadata,
}

#[derive(Clone, Default)]
pub struct MediaMetadata {
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub iso: Option<i64>,
    pub focal_length: Option<f64>,
    pub aperture: Option<f64>,
    pub exposure_time: Option<f64>,
    pub shutter_speed: Option<f64>,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    #[default]
    Original,
    Jpeg,
    Png,
}

impl ExportFormat {
    pub fn stored(&self) -> &'static str {
        match self {
            ExportFormat::Original => "original",
            ExportFormat::Jpeg => "jpeg",
            ExportFormat::Png => "png",
        }
    }

    pub fn extension(&self) -> Option<&'static str> {
        match self {
            ExportFormat::Original => None,
            ExportFormat::Jpeg => Some("jpg"),
            ExportFormat::Png => Some("png"),
        }
    }

    pub fn read(stored: impl AsRef<str>) -> ExportFormat {
        match stored.as_ref() {
            "jpeg" => ExportFormat::Jpeg,
            "png" => ExportFormat::Png,
            _ => ExportFormat::Original,
        }
    }
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AlbumInfo {
    pub id: i64,
    pub name: String,
    pub count: usize,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BrowseItem {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub is_video: bool,
    pub is_live_video: bool,
    pub favorite: bool,
    pub hidden: bool,
    pub edited: bool,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BrowsePage {
    pub items: Vec<BrowseItem>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub albums: Vec<AlbumInfo>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct MediaSelection {
    pub standard: bool,
    pub live: bool,
    pub live_videos: bool,
    pub portrait: bool,
    pub portrait_original: bool,
    pub panorama: bool,
    pub burst: bool,
    pub burst_all: bool,
    pub screenshots: bool,
    pub videos: bool,
    pub slow_motion: bool,
    pub favorites_only: bool,
    pub include_hidden: bool,
    pub include_edited: bool,
}

impl Default for MediaSelection {
    fn default() -> Self {
        Self {
            standard: true,
            live: true,
            live_videos: false,
            portrait: true,
            portrait_original: false,
            panorama: true,
            burst: true,
            burst_all: false,
            screenshots: true,
            videos: true,
            slow_motion: true,
            favorites_only: false,
            include_hidden: true,
            include_edited: true,
        }
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaSupport {
    pub database: bool,
    pub portrait: bool,
    pub panorama: bool,
    pub burst: bool,
    pub screenshots: bool,
    pub slow_motion: bool,
    pub portrait_original: bool,
    pub favorites: bool,
    pub hidden: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct MediaClassification {
    pub known: bool,
    pub support: MediaSupport,
    pub live: bool,
    pub live_video: bool,
    pub portrait: bool,
    pub portrait_original: bool,
    pub portrait_render: bool,
    pub panorama: bool,
    pub burst: Option<bool>,
    pub screenshot: bool,
    pub slow_motion: bool,
    pub favorite: bool,
    pub hidden: bool,
    pub edited: bool,
    pub trashed: bool,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaCounts {
    pub standard: usize,
    pub live: usize,
    pub live_videos: usize,
    pub portrait: usize,
    pub portrait_original: usize,
    pub panorama: usize,
    pub burst: usize,
    pub burst_all: usize,
    pub screenshots: usize,
    pub videos: usize,
    pub slow_motion: usize,
    pub favorites: usize,
    pub hidden: usize,
}

impl MediaCounts {
    pub fn add(&mut self, file: &Media) {
        if file.classification.trashed {
            return;
        }

        if file.classification.favorite {
            self.favorites += 1;
        }
        if file.classification.hidden {
            self.hidden += 1;
        }

        if file.is_standard() {
            self.standard += 1;
        }
        if file.classification.live && !file.is_live_video() {
            self.live += 1;
        }
        if file.is_live_video() {
            self.live_videos += 1;
        }
        if file.classification.portrait && !file.classification.portrait_render {
            self.portrait += 1;
        }
        if file.classification.portrait_original {
            self.portrait_original += 1;
        }
        if file.classification.panorama {
            self.panorama += 1;
        }
        if let Some(pick) = file.classification.burst {
            self.burst_all += 1;
            if pick {
                self.burst += 1;
            }
        }
        if file.classification.screenshot {
            self.screenshots += 1;
        }
        if file.classification.slow_motion {
            self.slow_motion += 1;
        } else if file.is_video() && !file.is_live_video() {
            self.videos += 1;
        }
    }
}

impl Media {
    pub fn is_live_video(&self) -> bool {
        self.still.is_some() || self.classification.live_video
    }

    /// The time the file is named and dated with.
    pub fn taken(&self) -> chrono::NaiveDateTime {
        self.still.unwrap_or(self.mtime)
    }

    /// A film, or a Live Photo's clip.
    pub fn is_video(&self) -> bool {
        matches!(
            extension(&self.path).as_deref(),
            Some("mov" | "mp4" | "m4v")
        )
    }

    /// iPhone screenshots are always saved as PNG.
    pub fn is_screenshot(&self) -> bool {
        self.classification.screenshot || matches!(extension(&self.path).as_deref(), Some("png"))
    }

    pub fn is_standard(&self) -> bool {
        if self.classification.known {
            !self.is_video()
                && !self.classification.live
                && !self.classification.portrait
                && !self.classification.panorama
                && self.classification.burst.is_none()
                && !self.classification.screenshot
        } else {
            !self.is_video() && !self.is_live_video()
        }
    }

    pub fn selected(&self, selection: MediaSelection) -> bool {
        if self.classification.trashed {
            return false;
        }
        if selection.favorites_only && !self.classification.favorite {
            return false;
        }
        if !selection.include_hidden && self.classification.hidden {
            return false;
        }
        if !selection.include_edited && self.classification.edited {
            return false;
        }
        if self.is_live_video() {
            return selection.live_videos;
        }
        if self.classification.live {
            return selection.live;
        }
        if self.classification.portrait {
            if self.classification.portrait_render {
                return selection.portrait;
            }
            if self.classification.portrait_original {
                return selection.portrait && selection.portrait_original;
            }
            return selection.portrait;
        }
        if self.classification.panorama {
            return selection.panorama;
        }
        if let Some(pick) = self.classification.burst {
            return selection.burst && (pick || selection.burst_all);
        }
        if self.classification.screenshot {
            return selection.screenshots;
        }
        if self.classification.slow_motion {
            return selection.slow_motion;
        }
        if self.is_video() {
            return selection.videos;
        }
        self.is_standard() && selection.standard
    }
}

fn media_counts(media: &[Media], range: Range, keys: &HashSet<Key>) -> MediaCounts {
    let mut counts = MediaCounts::default();
    for file in media
        .iter()
        .filter(|file| range.takes(local(file.taken()).date()) && !keys.contains(&key(file)))
    {
        counts.add(file);
    }
    counts
}

fn fills_metadata(settings: MetadataSettings) -> bool {
    matches!(settings.location, MetadataMode::FillMissing)
        || matches!(settings.camera, MetadataMode::FillMissing)
        || matches!(settings.title, MetadataMode::FillMissing)
}

/// The phone we are on, and its camera roll. Choosing another phone, or this
/// one leaving, takes the roll with it.
pub struct Phone {
    pub udid: String,
    /// None until the phone is ready and a reading starts.
    pub roll: Option<Roll>,
}

pub enum Roll {
    Reading {
        /// Which reading this is. A walk that has been left behind can still
        /// report before it notices, about a question we have stopped asking.
        ticket: u64,
        seen: usize,
        /// Every photo announced so far: the only ones whose thumbnails may
        /// be served before the walk ends. The last is the one just found,
        /// which the window deals onto its prints while it waits for the count.
        announced: Vec<String>,
        /// Why the last walk failed. It is tried again until one gets through.
        failed: Option<String>,
    },
    /// Everything worth importing. The window is sent the tally, not the list.
    Done {
        media: Vec<Media>,
        albums: Vec<AlbumInfo>,
        album_paths: HashMap<i64, HashSet<String>>,
    },
}

/// What a copy needs, taken under the lock when it starts.
pub struct Import {
    pub udid: String,
    pub path: PathBuf,
    pub settings: Settings,
    pub media: Vec<Media>,
    pub metadata: Vec<Media>,
    pub album_names: HashMap<String, String>,
    pub cancel: Arc<AtomicBool>,
}

/// A reading to start: which phone, and the ticket its answers carry.
pub type Reading = (String, u64);

/// What to start after a change: the camera roll to read, and the folder to read.
pub type Next = (Option<Reading>, Option<PathBuf>);

/// A phone as the app remembers it: a hash of its udid, so the file the app
/// keeps names no phone.
pub fn phone_key(udid: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("rollport phone {udid}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One counter for the whole process, so a ticket is never handed out twice.
static TICKETS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What a folder names files with until someone says otherwise.
pub fn default_layout() -> String {
    "{mtime:%Y-%m-%d_%H-%M-%S}_{name}".to_string()
}

/// AFC reports a UTC instant. A file taken at 20:57 in Berlin should be called
/// 20-57, not 19-57, so names are printed in this machine's timezone.
pub fn local(mtime: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
    use chrono::TimeZone;

    chrono::Local.from_utc_datetime(&mtime).naive_local()
}

/// A date, printed by a format string we did not write. chrono panics rather
/// than erring on a specifier it cannot parse, and this runs inside the lock
/// that every other thread needs, so a bad layout would take the app with it.
fn stamp(mtime: chrono::NaiveDateTime, format: &str) -> String {
    use chrono::format::{Item, StrftimeItems};
    use std::fmt::Write;

    let items: Vec<Item> = StrftimeItems::new(format).collect();

    if items.iter().any(|item| matches!(item, Item::Error)) {
        return String::new();
    }

    // %z and its kin parse cleanly and then ask a naive time for an offset it
    // does not have. chrono answers with a formatting error, and `to_string`
    // turns that into a panic, so the printing is done where the error can be
    // caught rather than where it can only be raised.
    let mut out = String::new();

    match write!(out, "{}", mtime.format_with_items(items.into_iter())) {
        Ok(()) => out,
        Err(_) => String::new(),
    }
}

pub fn render(layout: &str, name: &str, mtime: chrono::NaiveDateTime) -> String {
    render_with_album(layout, name, mtime, None)
}

pub fn render_with_album(
    layout: &str,
    name: &str,
    mtime: chrono::NaiveDateTime,
    album: Option<&str>,
) -> String {
    let mut out = String::new();
    let mut rest = layout;

    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);

        let Some(close) = rest[open..].find('}') else {
            break;
        };

        match rest[open + 1..open + close].split_once(':') {
            Some(("mtime", format)) => out.push_str(&stamp(mtime, format)),
            None if &rest[open + 1..open + close] == "name" => out.push_str(name),
            None if &rest[open + 1..open + close] == "album" => {
                out.push_str(&sanitize_folder_name(album.unwrap_or("Camera Roll")))
            }
            _ => {}
        }

        rest = &rest[open + close + 1..];
    }

    out.push_str(rest);
    out
}

pub fn sanitize_folder_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c < ' ' || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches([' ', '.']).to_string();
    if cleaned.is_empty() {
        "Camera Roll".to_string()
    } else {
        cleaned
    }
}

/// How far back this run reaches. `Last` keeps counting from today, so "the
/// last 30 days" still means that after midnight; `Between` is two fixed days,
/// because a range you typed should not move under you.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(
    tag = "range",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Range {
    Everything,
    Last {
        days: u32,
    },
    Between {
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    },
}

impl Range {
    pub fn takes(&self, day: chrono::NaiveDate) -> bool {
        match self {
            Range::Everything => true,
            // Seven days ending today is today and the six before it. Counting
            // back a full seven from today would take eight.
            // Subtracting a span from a date panics on overflow rather than
            // erring, and this runs inside the lock every other thread needs.
            // A range that reaches past the start of time reaches everything.
            Range::Last { days } => {
                let back = chrono::Duration::days(days.saturating_sub(1).into());

                chrono::Local::now()
                    .date_naive()
                    .checked_sub_signed(back)
                    .is_none_or(|first| day >= first)
            }
            Range::Between { from, to } => day >= *from && day <= *to,
        }
    }
}

/// What a folder takes in. Leaving the video half of a Live Photo behind and
/// taking no videos at all were once two answers, and their combinations were
/// never all legal — "photos only, but bring the Live Photo videos" cannot mean
/// anything. So they are one answer.
///
/// It travels with the folder, because it decides what ends up in there and it
/// means the same thing every time it is read. A date range does not: "the last
/// seven days" is a different week tomorrow, which is why that one is never
/// written down.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Takes {
    Everything,
    /// A Live Photo's .mov is part of a picture rather than a film of its own,
    /// and it is most of what a camera roll weighs.
    NoLiveVideos,
    Photos,
    Videos,
    /// iPhone screenshots are saved as PNG; skip them to keep only camera photos.
    NoScreenshots,
    Selection(MediaSelection),
}

impl Takes {
    pub fn takes(&self, file: &Media) -> bool {
        if file.classification.trashed {
            return false;
        }
        match self {
            Takes::Everything => true,
            Takes::NoLiveVideos => !file.is_live_video(),
            Takes::Photos => !file.is_video(),
            Takes::Videos => file.is_video() && !file.is_live_video(),
            Takes::NoScreenshots => !file.is_screenshot(),
            Takes::Selection(selection) => file.selected(*selection),
        }
    }

    /// How the folder writes it down, and how it reads it back.
    pub fn stored(&self) -> String {
        match self {
            Takes::Everything => "everything".into(),
            Takes::NoLiveVideos => "noLiveVideos".into(),
            Takes::Photos => "photos".into(),
            Takes::Videos => "videos".into(),
            Takes::NoScreenshots => "noScreenshots".into(),
            Takes::Selection(selection) => {
                serde_json::to_string(selection).unwrap_or_else(|_| "{}".into())
            }
        }
    }

    /// A folder that has never said, and one that says something we do not
    /// know, both take everything: that is what a new folder does.
    pub fn read(stored: impl AsRef<str>) -> Takes {
        let stored = stored.as_ref();
        if let Ok(selection) = serde_json::from_str(stored) {
            return Takes::Selection(selection);
        }

        [
            Takes::Everything,
            Takes::NoLiveVideos,
            Takes::Photos,
            Takes::Videos,
            Takes::NoScreenshots,
        ]
        .into_iter()
        .find(|takes| takes.stored() == stored)
        .unwrap_or(Takes::Everything)
    }
}

/// A path as it should be read: `~/Pictures/Camera`, not the whole thing.
/// Git Bash sets HOME to somewhere else on Windows, so the home is asked of
/// the system, and the separator is the system's.
pub fn shorten(path: &std::path::Path) -> String {
    match std::env::home_dir()
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) => std::path::Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// A name the folder can hold: something, and something under the folder
/// itself. `/Users/me/{name}` and `../{name}` would put photos where the folder
/// cannot account for them.
///
/// And a name Windows can hold, on every machine: the folder keeps its layout
/// when it moves, so `15:04_IMG_0001.HEIC` named on a Mac is a folder Windows
/// cannot sync into. These are the CLI's rules.
pub fn check_name(rendered: &str) -> Result<(), &'static str> {
    use std::path::{Component, Path};

    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let portable = |part: &str| {
        let stem = part.split('.').next().unwrap_or_default();

        !part.ends_with([' ', '.'])
            && !part.chars().any(|c| c < ' ' || r#"<>:"|?*\"#.contains(c))
            && !RESERVED.contains(&stem.to_ascii_uppercase().as_str())
    };

    // Asked first: `..` is also a name Windows cannot hold, and "out of the
    // folder" is the answer that says what is wrong with it.
    if rendered.trim().is_empty()
        || rendered.ends_with('/')
        || !Path::new(rendered)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("The pattern must name a file inside this folder.");
    }

    if !rendered.split('/').all(portable) {
        return Err(
            "This name would not work on Windows. Leave out < > : \" | ? * \\ and names like CON.",
        );
    }

    Ok(())
}

/// The same question asked of a layout before any file is named with it, plus
/// the two the CLI learned to ask. A pattern without {name} gives every file
/// the same name, and nine thousand photos land as _1 to _9000. A date format
/// that prints nothing is a token that vanishes without saying so. The answer
/// is the first reason that applies, in words the window shows as they are.
pub fn check_layout(layout: &str) -> Result<(), &'static str> {
    // Asked of what the layout prints, not of what it says: `{{name}}` holds
    // the four letters and prints none of them.
    let printed = example(layout);

    if !printed.contains("IMG_0001.HEIC") {
        return Err("Add {name}. Without it, every file gets the same name.");
    }

    // Anything else between braces prints nothing: `{mtime}_{name}` would
    // name every file `_IMG_0001.HEIC`.
    let mut rest = layout;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let token = &rest[open + 1..open + close];
        if token != "name" && token != "album" && !token.starts_with("mtime:") {
            return Err("Only {name}, {album} and {mtime:…} work between braces.");
        }
        rest = &rest[open + close + 1..];
    }

    let dates_print = layout.match_indices("{mtime:").all(|(at, opener)| {
        let format = at + opener.len();

        layout[format..]
            .find('}')
            .is_some_and(|close| !stamp(specimen(), &layout[format..format + close]).is_empty())
    });

    if !dates_print {
        return Err("A {mtime:…} in this pattern gives no date. Use codes like %Y, %m and %d.");
    }

    check_name(&printed)
}

/// The instant a layout is spelled against when there is no file to spell.
fn specimen() -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 9, 2)
        .and_then(|day| day.and_hms_opt(15, 4, 11))
        .unwrap_or_default()
}

/// The same layout, shown against a file that does not exist.
pub fn example(layout: &str) -> String {
    render_with_album(layout, "IMG_0001.HEIC", specimen(), Some("Vacation"))
}

/// Enough to answer "how long is this going to take".
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub bytes: u64,
    pub total_bytes: u64,
    /// Seconds left, at a rate that leans on the recent past. None until a
    /// rate is worth quoting.
    pub eta: Option<u64>,
    /// The file that landed last, by path on the phone: what the window deals
    /// onto its prints, at its own pace. Never a Live Photo's clip.
    pub latest: Option<String>,
}

/// What could not be copied. A count with nothing to name is a number the
/// user can do nothing with, so the two are one thing or neither.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Trouble {
    /// How many files were left on the phone.
    pub failed: usize,
    /// The first of them, by its own name, and what it said. Empty when a
    /// worker crashed before it could say which file it was on.
    pub name: String,
    pub reason: String,
}

/// The import while it runs, then what it did. Stop is the only action a
/// running copy takes, through its cancel flag.
#[derive(Serialize, Clone)]
#[serde(tag = "run", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Run {
    Copying {
        #[serde(flatten)]
        progress: Progress,
        #[serde(skip)]
        cancel: Arc<AtomicBool>,
    },
    Finished(Report),
}

/// What a run did, and how it ended.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub imported: usize,
    /// Existing files whose missing metadata was processed.
    pub updated: usize,
    /// What was actually fetched, and how long it took to fetch it.
    pub bytes: u64,
    pub seconds: u64,
    #[serde(flatten)]
    pub end: End,
    /// One bad file does not end a run; it is reported at the end of it.
    pub trouble: Option<Trouble>,
    /// The newest few it copied, by path on the phone: the report's prints.
    pub newest: Vec<String>,
    /// The phone it copied from. Its Continue is only for that phone, and its
    /// prints are that phone's.
    pub udid: String,
}

#[derive(Serialize, Clone)]
#[serde(tag = "end", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum End {
    Done,
    Stopped,
    /// Stopped before the next file would leave the disk too full.
    Full,
    /// The phone left during the copy.
    Unplugged,
    Failed {
        reason: String,
    },
}

/// What a folder says about itself, read out of its own rollport-library.db. These are the
/// folder's answers, so they travel with it.
#[derive(Clone)]
pub struct FolderFacts {
    /// Every file it has taken. Empty for a folder that is not a library.
    pub keys: HashSet<Key>,
    /// Files whose missing metadata has already been filled.
    pub metadata_keys: HashSet<Key>,
    /// When it last took anything, in seconds. None until it has.
    pub last: Option<i64>,
    /// Room an import may use on the disk the folder sits on.
    pub free: u64,
    /// The folder is on a network drive.
    pub network: bool,
    pub settings: Settings,
}

/// The folder's own answers about importing: what the person set, and
/// rollport-library.db's once it has imported.
#[derive(Clone)]
pub struct Settings {
    pub layout: String,
    pub takes: Takes,
    pub metadata: MetadataSettings,
    pub export_format: ExportFormat,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum MetadataMode {
    Preserve,
    #[default]
    FillMissing,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MetadataSettings {
    pub location: MetadataMode,
    pub camera: MetadataMode,
    pub title: MetadataMode,
}

/// What a new library starts with.
impl Default for Settings {
    fn default() -> Settings {
        Settings {
            layout: default_layout(),
            takes: Takes::Selection(MediaSelection::default()),
            metadata: MetadataSettings::default(),
            export_format: ExportFormat::Original,
        }
    }
}

/// Where photos go, and how far we have got with it. A folder's own answers
/// cannot be spelled before it has given them, so they live inside the one
/// variant that has them rather than being defaulted everywhere else.
pub enum Folder {
    /// The folder offered and not yet taken: `~/Pictures/iPhone`, where the
    /// system has a Pictures folder, or one picked or dropped since.
    Unset {
        suggested: Option<PathBuf>,
    },
    /// Chosen, and being read.
    Opening(PathBuf),
    /// Chosen, and unusable. We say so rather than calling it empty.
    Broken {
        path: PathBuf,
        reason: String,
    },
    Known {
        path: PathBuf,
        facts: FolderFacts,
    },
}

impl Folder {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Folder::Unset { .. } => None,
            Folder::Opening(path) | Folder::Broken { path, .. } | Folder::Known { path, .. } => {
                Some(path)
            }
        }
    }

    pub fn facts(&self) -> Option<&FolderFacts> {
        match self {
            Folder::Known { facts, .. } => Some(facts),
            _ => None,
        }
    }
}

/// The same thing, as the window is shown it.
#[derive(Serialize, Clone)]
#[serde(
    tag = "folder",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FolderView {
    Unset {
        suggested: Option<String>,
    },
    Opening,
    Broken {
        path: String,
        reason: String,
    },
    Known {
        path: String,
        /// Files here were named with the layout, so it cannot change.
        frozen: bool,
        last_import: Option<i64>,
        free: u64,
        network: bool,
        /// What it names files with, and that layout spelled against a file.
        layout: String,
        naming: String,
        takes: Takes,
        metadata: MetadataSettings,
        export_format: ExportFormat,
    },
}

/// The chosen phone's camera roll, as the window is shown it.
#[derive(Serialize, Clone)]
#[allow(clippy::large_enum_variant)]
#[serde(
    tag = "roll",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RollView {
    Reading {
        seen: usize,
        /// The photo just found, by path on the phone.
        latest: Option<String>,
        failed: Option<String>,
    },
    Done {
        /// What the folder takes and the range let through. Its newest are
        /// the prints of a screen with nothing new.
        all: Batch,
        /// Those of them the folder has never taken.
        new: Batch,
        /// Existing files whose metadata has not been enriched yet.
        metadata: Batch,
        /// Counts before the media checkboxes are applied.
        kinds: MediaCounts,
        new_kinds: MediaCounts,
        support: MediaSupport,
        albums: Vec<AlbumInfo>,
        selected_album: Option<i64>,
    },
}

/// Where the photos come from. It changes on its own — phones attach while you
/// are choosing a folder — so it is one field of the view, not the shape of it.
#[derive(Serialize, Clone)]
#[serde(
    tag = "source",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Source {
    /// usbmuxd is not answering. On Windows, that means no Apple drivers.
    Unavailable { reason: String },
    /// Nothing is plugged in.
    Missing,
    Listed {
        /// Every attached device, for the source menu.
        devices: Vec<Device>,
        /// The one the window is about. None while a copy winds down or a
        /// report waits for a phone that is not among them.
        chosen: Option<Device>,
    },
}

/// What the window is shown, derived from the state. The window works out
/// what to show from these facts in `screen(flow)`.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    pub source: Source,
    pub folder: FolderView,
    pub roll: Option<RollView>,
    pub run: Option<Run>,
    /// The one argument to this run, never written down.
    pub range: Range,
    pub allow_wifi: bool,
}

pub struct State {
    /// What usbmuxd says is plugged in. Only the watcher writes it.
    pub devices: Devices,
    /// Always a listed phone: one that leaves is dropped.
    pub phone: Option<Phone>,
    pub run: Option<Run>,
    pub folder: Folder,
    pub range: Range,
    pub album_filter: Option<i64>,
    pub allow_wifi: bool,
    /// The folder each phone imports into, by `phone_key`. Taking a phone
    /// opens its folder; one never seen is offered the folder in use.
    pub folders: HashMap<String, PathBuf>,
    /// When the last copy lost its phone. A cable that blinks for a moment
    /// should not need a person to press Continue; one put back much later
    /// was taken out on purpose.
    pub unplugged_at: Option<std::time::Instant>,
    /// How far the last copy had got, as shown: (files, bytes). A copy that
    /// continues one that did not finish counts on from there, not from 0%.
    pub reached: Option<(usize, u64)>,
    /// What the running copy counts on from.
    pub carried: (usize, u64),
}

/// How long after an unplug the same phone coming back continues on its own.
pub const RESUME_WITHIN: std::time::Duration = std::time::Duration::from_secs(10 * 60);

impl State {
    /// Nothing plugged in, nothing chosen, nothing counted.
    pub fn new() -> State {
        State {
            devices: Devices::Listed(Vec::new()),
            phone: None,
            run: None,
            folder: Folder::Unset { suggested: None },
            range: Range::Everything,
            album_filter: None,
            allow_wifi: false,
            folders: HashMap::new(),
            unplugged_at: None,
            reached: None,
            carried: (0, 0),
        }
    }

    /// Offer a picked or dropped folder, not yet taken: Use this folder takes
    /// it. False once a folder is in use; then a pick takes it at once.
    pub fn offer_destination(&mut self, path: PathBuf) -> bool {
        match &mut self.folder {
            Folder::Unset { suggested } => {
                *suggested = Some(path);
                true
            }
            _ => false,
        }
    }

    /// Where photos go. Answers the folder to read, if it must be read: one we
    /// already know needs no second read, and one that broke may be fixed.
    /// With a phone in use, the folder becomes that phone's. With none — a
    /// report that waited for its phone, put away by this choice — a ready
    /// phone is taken, and the folder is its.
    pub fn choose_destination(&mut self, path: PathBuf) -> Option<PathBuf> {
        if !self.act() {
            return None;
        }

        // Its own folder is set aside: this one was chosen.
        self.take_ready();

        if let Some(phone) = &self.phone {
            self.folders.insert(phone_key(&phone.udid), path.clone());
        }

        if matches!(&self.folder, Folder::Known { path: on, .. } if *on == path) {
            return None;
        }

        self.folder = Folder::Opening(path.clone());
        Some(path)
    }

    /// A read of the folder ended. An answer about a folder we have left says
    /// nothing about the one we are on.
    pub fn opened(&mut self, path: &Path, read: Result<FolderFacts, String>) {
        // Only on the folder being opened: a second read of the same folder,
        // landing late, would put back the settings changed since.
        if !matches!(&self.folder, Folder::Opening(on) if on == path) {
            return;
        }

        let path = path.to_path_buf();

        self.folder = match read {
            Ok(facts) => Folder::Known { path, facts },
            Err(reason) => Folder::Broken { path, reason },
        }
    }

    /// How far back to reach, for this run only.
    pub fn set_range(&mut self, range: Range) {
        if self.act() {
            self.range = range
        }
    }

    /// What the folder names files. Answers the folder whose rollport-library.db to
    /// write, if it changed, or why the pattern is refused.
    pub fn set_layout(&mut self, layout: String) -> Result<Option<PathBuf>, &'static str> {
        if !self.act() {
            return Ok(None);
        }

        check_layout(&layout)?;

        let Folder::Known { path, facts } = &mut self.folder else {
            return Ok(None);
        };

        facts.settings.layout = layout;
        Ok(Some(path.clone()))
    }

    /// What the folder takes in, from now on. Answers the folder whose
    /// rollport-library.db to write.
    pub fn set_takes(&mut self, takes: Takes) -> Option<PathBuf> {
        if !self.act() {
            return None;
        }

        let Folder::Known { path, facts } = &mut self.folder else {
            return None;
        };

        facts.settings.takes = takes;
        Some(path.clone())
    }

    pub fn set_media_options(&mut self, options: MediaSelection) -> Option<PathBuf> {
        self.set_takes(Takes::Selection(options))
    }

    pub fn set_metadata_options(&mut self, metadata: MetadataSettings) -> Option<PathBuf> {
        if !self.act() {
            return None;
        }

        let Folder::Known { path, facts } = &mut self.folder else {
            return None;
        };

        facts.settings.metadata = metadata;
        facts.metadata_keys.clear();
        Some(path.clone())
    }

    pub fn set_export_format(&mut self, format: ExportFormat) -> Option<PathBuf> {
        if !self.act() {
            return None;
        }

        let Folder::Known { path, facts } = &mut self.folder else {
            return None;
        };

        facts.settings.export_format = format;
        Some(path.clone())
    }

    pub fn set_album_filter(&mut self, album_id: Option<i64>) {
        if self.act() {
            self.album_filter = album_id;
        }
    }

    pub fn set_allow_wifi(&mut self, allow: bool) {
        self.allow_wifi = allow;
    }

    /// What usbmuxd said. A phone that has left takes its camera roll with it,
    /// so plugging it back in reads it again instead of showing the old
    /// answer, or the old failure, for ever.
    pub fn devices(&mut self, devices: Devices) -> Next {
        self.devices = devices;

        if self
            .phone
            .as_ref()
            .is_some_and(|phone| self.listed(&phone.udid).is_none())
        {
            // A copy is always of this phone, so it has just left with four
            // workers still reading it. Each would spend three goes and a
            // timeout on every file that is left: an hour of a progress bar
            // that cannot finish.
            self.stop();
            self.phone = None;
        }

        let folder = self.take_ready();
        (self.reading_needed(), folder)
    }

    /// Commit the pick. A phone that is not listed, or is already the one we
    /// are on, changes nothing.
    pub fn choose_device(&mut self, udid: String) -> Next {
        if !self.act() || self.listed(&udid).is_none() || self.on(&udid) {
            return (None, None);
        }

        let folder = self.take(udid);
        (self.reading_needed(), folder)
    }

    /// From now on we are on this phone, and on its folder. A phone never
    /// imported is offered the folder in use, unless no phone has a folder
    /// yet: then the folder in use is everybody's, as before phones had one.
    /// Answers the folder to read.
    fn take(&mut self, udid: String) -> Option<PathBuf> {
        let known = self.folders.get(&phone_key(&udid)).cloned();
        self.phone = Some(Phone { udid, roll: None });

        match known {
            Some(path) if self.folder.path() == Some(path.as_path()) => None,
            Some(path) => {
                self.folder = Folder::Opening(path.clone());
                Some(path)
            }
            None if self.folders.is_empty() => None,
            None => {
                if let Some(path) = self.folder.path() {
                    self.folder = Folder::Unset {
                        suggested: Some(path.to_path_buf()),
                    }
                }
                None
            }
        }
    }

    /// With no phone, take a ready one, the report's phone first, but never
    /// during a copy: a copy that is winding down after its phone left still
    /// holds the only handle that can stop it. Answers the folder to read.
    fn take_ready(&mut self) -> Option<PathBuf> {
        if self.phone.is_some() || self.copying() {
            return None;
        }

        let Devices::Listed(devices) = &self.devices else {
            return None;
        };

        let reported = match &self.run {
            Some(Run::Finished(report)) => Some(report.udid.as_str()),
            _ => None,
        };
        let ready = devices
            .iter()
            .filter(|device| matches!(device, Device::Ready { .. }));
        let udid = ready
            .clone()
            .find(|device| Some(device.udid()) == reported)
            // A report that left some waits for its phone: another phone
            // would put it away unseen, so that one waits to be chosen.
            .or_else(|| self.awaited().is_none().then(|| ready.clone().next())?)?
            .udid()
            .to_string();

        // A report of another phone is over: its count and its Continue
        // would be about this one.
        if reported.is_some_and(|reported| reported != udid) {
            self.run = None
        }

        self.take(udid)
    }

    /// Read the camera roll again, after a failure or a photo taken since,
    /// and the folder, which another tool may have imported into. Answers the
    /// reading to start and the folder to read.
    pub fn rescan(&mut self) -> Next {
        if !self.act() {
            return (None, None);
        }

        if let Some(phone) = &mut self.phone {
            phone.roll = None
        }

        let folder = self.take_ready().or_else(|| match &self.folder {
            Folder::Known { path, .. } => Some(path.clone()),
            _ => None,
        });

        (self.reading_needed(), folder)
    }

    /// The reading to start, if one is due: the phone we are on is ready and
    /// its camera roll is not read or being read.
    pub fn reading_needed(&mut self) -> Option<Reading> {
        let udid = self.phone.as_ref()?.udid.clone();

        if !matches!(self.listed(&udid), Some(Device::Ready { .. })) {
            return None;
        }

        let phone = self.phone.as_mut()?;

        if phone.roll.is_some() {
            return None;
        }

        let ticket = TICKETS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        phone.roll = Some(Roll::Reading {
            ticket,
            seen: 0,
            announced: Vec::new(),
            failed: None,
        });

        Some((udid, ticket))
    }

    /// A hundred more files seen. Answers whether the walk should go on.
    pub fn roll_seen(&mut self, ticket: u64, count: usize, latest: Option<String>) -> bool {
        let Some(Roll::Reading {
            seen,
            announced,
            failed,
            ..
        }) = self.reading(ticket)
        else {
            return false;
        };

        *seen = count;
        *failed = None;

        // A hundred files with no new photo still name the same one again.
        if let Some(path) = latest
            && announced.last() != Some(&path)
        {
            announced.push(path)
        }

        true
    }

    /// A walk ended. Answers whether to try again.
    #[cfg(test)]
    pub fn roll_read(&mut self, ticket: u64, result: Result<Vec<Media>, String>) -> bool {
        self.roll_read_with_albums(ticket, result, Vec::new(), HashMap::new())
    }

    pub fn roll_read_with_albums(
        &mut self,
        ticket: u64,
        result: Result<Vec<Media>, String>,
        albums: Vec<AlbumInfo>,
        album_paths: HashMap<i64, HashSet<String>>,
    ) -> bool {
        let Some(roll) = self.reading(ticket) else {
            return false;
        };

        match result {
            Ok(media) => {
                *roll = Roll::Done {
                    media,
                    albums,
                    album_paths,
                };

                // The window is about the next run now, unless the report is
                // of this phone and left some: then its Continue is that run.
                // Never the copy that is running: dropping it drops the only
                // handle that can stop it.
                if !self.copying() && !self.resumable() {
                    self.run = None
                }

                false
            }
            Err(reason) => {
                if let Roll::Reading { failed, .. } = roll {
                    *failed = Some(reason)
                }

                true
            }
        }
    }

    /// Whether to continue a copy whose phone left, now that the same phone
    /// is back and read: once, and only soon after it left.
    pub fn auto_resume(&mut self) -> bool {
        let soon = self
            .unplugged_at
            .is_some_and(|at| at.elapsed() < RESUME_WITHIN);

        if !matches!(&self.run, Some(Run::Finished(report)) if matches!(report.end, End::Unplugged))
            || !self.resumable()
            || !matches!(
                self.phone.as_ref().and_then(|phone| phone.roll.as_ref()),
                Some(Roll::Done { .. })
            )
        {
            return false;
        }

        self.unplugged_at = None;
        soon
    }

    /// The report is of the phone we are on, and that run did not do all of it.
    fn resumable(&self) -> bool {
        self.awaited().is_some_and(|udid| self.on(udid))
    }

    /// The phone of a report whose run did not do all of it: its Continue
    /// is the next run, once that phone is read again. Not while the folder
    /// cannot be used: then the window shows the folder step, not the report.
    fn awaited(&self) -> Option<&str> {
        if !matches!(self.folder, Folder::Known { .. }) {
            return None;
        }

        match &self.run {
            Some(Run::Finished(report))
                if !matches!(report.end, End::Done) || report.trouble.is_some() =>
            {
                Some(&report.udid)
            }
            _ => None,
        }
    }

    /// The roll, while it is being read with this ticket.
    pub fn reading(&mut self, ticket: u64) -> Option<&mut Roll> {
        self.phone
            .as_mut()?
            .roll
            .as_mut()
            .filter(|roll| matches!(roll, Roll::Reading { ticket: t, .. } if *t == ticket))
    }

    fn listed(&self, udid: &str) -> Option<&Device> {
        match &self.devices {
            Devices::Listed(devices) => devices.iter().find(|device| device.udid() == udid),
            Devices::Unavailable { .. } => None,
        }
    }

    fn on(&self, udid: &str) -> bool {
        self.phone.as_ref().is_some_and(|phone| phone.udid == udid)
    }

    /// The device the window is about: our phone, or else the first listed.
    /// With no phone, a copy winding down and a report waiting for its phone
    /// are about that phone, and show no other.
    fn shown(&self) -> Option<&Device> {
        if let Some(phone) = &self.phone {
            return self.listed(&phone.udid);
        }

        if self.copying() {
            return None;
        }

        if let Some(udid) = self.awaited() {
            return self.listed(udid);
        }

        match &self.devices {
            Devices::Listed(devices) => devices.first(),
            Devices::Unavailable { .. } => None,
        }
    }

    /// Every action of the person except Stop. Refused while a copy runs: it
    /// owns the phone, the folder and the settings it started with, and its
    /// cancel handle is the only way to stop it. Otherwise a finished report is
    /// put away: the question has changed.
    fn act(&mut self) -> bool {
        if self.copying() {
            return false;
        }

        self.run = None;
        true
    }

    /// Start a copy of what is new. Answers what the copy needs: the phone,
    /// the folder with its settings, and the list the button promised.
    pub fn start_import(&mut self) -> Option<Import> {
        self.start_import_filtered(None)
    }

    pub fn start_selected_import(&mut self, paths: Vec<String>) -> Option<Import> {
        let selected: HashSet<String> = paths.into_iter().collect();
        if selected.is_empty() {
            return None;
        }
        self.start_import_filtered(Some(selected))
    }

    fn start_import_filtered(&mut self, only_paths: Option<HashSet<String>>) -> Option<Import> {
        // Continue goes on from where the unfinished copy of this phone was.
        let carried = if only_paths.is_none() && self.resumable() {
            self.reached.unwrap_or_default()
        } else {
            (0, 0)
        };

        if !self.act() {
            return None;
        }

        let (
            Some(Device::Ready { udid, .. }),
            Some(Roll::Done {
                media,
                albums,
                album_paths,
            }),
            Folder::Known { path, facts },
        ) = (
            self.phone
                .as_ref()
                .and_then(|phone| self.listed(&phone.udid)),
            self.phone.as_ref().and_then(|phone| phone.roll.as_ref()),
            &self.folder,
        )
        else {
            return None;
        };

        let mut album_names: HashMap<String, String> = HashMap::new();
        for album in albums {
            if let Some(paths) = album_paths.get(&album.id) {
                for p in paths {
                    album_names
                        .entry(p.clone())
                        .or_insert_with(|| album.name.clone());
                }
            }
        }

        let all_media = media;
        let album_set = self.album_filter.and_then(|id| album_paths.get(&id));
        let media: Vec<Media> = if let Some(only) = &only_paths {
            all_media
                .iter()
                .filter(|file| only.contains(&file.path) && !file.classification.trashed)
                .cloned()
                .collect()
        } else {
            new(all_media, facts.settings.takes, self.range, &facts.keys)
                .filter(|file| album_set.is_none_or(|set| set.contains(&file.path.to_lowercase())))
                .cloned()
                .collect()
        };
        let metadata = if only_paths.is_none() && fills_metadata(facts.settings.metadata) {
            let none = HashSet::new();
            new(all_media, facts.settings.takes, self.range, &none)
                .filter(|file| {
                    album_set.is_none_or(|set| set.contains(&file.path.to_lowercase()))
                        && facts.keys.contains(&key(file))
                        && !facts.metadata_keys.contains(&key(file))
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };

        if media.is_empty() && metadata.is_empty() {
            return None;
        }

        let import = Import {
            udid: udid.clone(),
            path: path.clone(),
            settings: facts.settings.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            media,
            metadata,
            album_names,
        };

        // The phone imports into this folder from now on.
        self.folders
            .insert(phone_key(&import.udid), import.path.clone());

        let (carried_files, carried_bytes) = carried;
        self.carried = carried;
        self.run = Some(Run::Copying {
            progress: Progress {
                done: carried_files,
                total: import.media.len() + import.metadata.len() + carried_files,
                bytes: carried_bytes,
                total_bytes: import
                    .media
                    .iter()
                    .chain(&import.metadata)
                    .map(|file| file.size)
                    .sum::<u64>()
                    + carried_bytes,
                eta: None,
                latest: None,
            },
            cancel: import.cancel.clone(),
        });

        Some(import)
    }

    /// How far the running copy has got.
    pub fn progress(&mut self, now: Progress) {
        let (carried_files, carried_bytes) = self.carried;
        if let Some(Run::Copying { progress, .. }) = &mut self.run {
            *progress = now;
            progress.done += carried_files;
            progress.total += carried_files;
            progress.bytes += carried_bytes;
            progress.total_bytes += carried_bytes;
        }
    }

    /// The copy ended, in any way, and the folder was read after it. The
    /// report always lands. Answers the reading to start: a phone that became
    /// ready during the copy waited for it.
    pub fn copied(
        &mut self,
        report: Report,
        path: &Path,
        read: Result<FolderFacts, String>,
    ) -> Next {
        self.reached = match &self.run {
            Some(Run::Copying { progress, .. }) => Some((progress.done, progress.bytes)),
            _ => None,
        };
        self.carried = (0, 0);

        // Only a phone that left clears `phone` during a copy. The files it
        // was on failed because it left; Continue fetches them once it is back.
        let unplugged = self.phone.is_none()
            && (matches!(report.end, End::Stopped) || report.trouble.is_some())
            && !matches!(report.end, End::Full | End::Failed { .. });
        self.unplugged_at = unplugged.then(std::time::Instant::now);
        let report = if unplugged {
            Report {
                end: End::Unplugged,
                trouble: None,
                ..report
            }
        } else {
            report
        };

        self.run = Some(Run::Finished(report));
        self.reread(path, read);
        let folder = self.take_ready();
        (self.reading_needed(), folder)
    }

    /// The folder we are on, read again after a copy or Check again. It keeps
    /// the settings in memory, which a folder not yet imported into does not
    /// hold, and takes the rest.
    pub fn reread(&mut self, path: &Path, read: Result<FolderFacts, String>) {
        // Check again took a phone, and with it the folder it imports into.
        if matches!(&self.folder, Folder::Opening(on) if on == path) {
            return self.opened(path, read);
        }

        let Folder::Known { path: on, facts } = &mut self.folder else {
            return;
        };

        if on != path {
            return;
        }

        match read {
            Ok(read) => {
                *facts = FolderFacts {
                    settings: facts.settings.clone(),
                    ..read
                }
            }
            Err(reason) => {
                self.folder = Folder::Broken {
                    path: path.to_path_buf(),
                    reason,
                }
            }
        }
    }

    /// Dismiss a finished or stopped import report, going back to the ready state.
    pub fn dismiss(&mut self) -> bool {
        if matches!(self.run, Some(Run::Finished(_))) {
            self.run = None;
            true
        } else {
            false
        }
    }

    /// Tell a running copy to stop after the chunk it is on.
    pub fn stop(&self) {
        if let Some(Run::Copying { cancel, .. }) = &self.run {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed)
        }
    }

    pub fn copying(&self) -> bool {
        matches!(self.run, Some(Run::Copying { .. }))
    }

    pub fn browse(
        &self,
        album_id: Option<i64>,
        favorites_only: bool,
        offset: usize,
        limit: usize,
    ) -> BrowsePage {
        let limit = limit.clamp(1, 200);
        let Some(Roll::Done {
            media,
            albums,
            album_paths,
        }) = self.phone.as_ref().and_then(|phone| phone.roll.as_ref())
        else {
            return BrowsePage {
                items: Vec::new(),
                total: 0,
                offset,
                limit,
                albums: Vec::new(),
            };
        };

        // An explicitly selected album that vanished is empty, not All.
        let album_set = match album_id {
            None => None,
            Some(id) => match album_paths.get(&id) {
                Some(set) => Some(set),
                None => {
                    return BrowsePage {
                        items: Vec::new(),
                        total: 0,
                        offset,
                        limit,
                        albums: albums.clone(),
                    };
                }
            },
        };
        let eligible = |file: &Media| {
            !file.classification.trashed
                && !file.is_live_video()
                && (!favorites_only || file.classification.favorite)
        };
        let item = |file: &Media| BrowseItem {
            path: file.path.clone(),
            name: crate::phone::name_of(&file.path).to_string(),
            size: file.size,
            mtime: file.taken().and_utc().timestamp(),
            is_video: file.is_video(),
            is_live_video: file.is_live_video(),
            favorite: file.classification.favorite,
            hidden: file.classification.hidden,
            edited: file.classification.edited,
        };
        fn select_page(
            media: &[Media],
            offset: usize,
            limit: usize,
            mut matches: impl FnMut(&Media) -> bool,
            item: impl Fn(&Media) -> BrowseItem,
        ) -> (usize, Vec<BrowseItem>) {
            let wanted = offset.saturating_add(limit);
            if media.len() >= 1024 && wanted <= 1024 {
                // Only the best prefix is needed for a shallow page. Keep the
                // original input index as a secondary key, matching the stable
                // timestamp sort even when many photos share the same second.
                let mut best = std::collections::BinaryHeap::with_capacity(wanted);
                let mut total = 0;
                // The same keys are ranked either way. Walk oldest-first snapshots
                // backwards so monotone input does not replace the heap at every row.
                let backwards = media[0].taken() < media[media.len() - 1].taken();
                for step in 0..media.len() {
                    let index = if backwards {
                        media.len() - 1 - step
                    } else {
                        step
                    };
                    let file = &media[index];
                    if !matches(file) {
                        continue;
                    }
                    total += 1;
                    let rank = (std::cmp::Reverse(file.taken()), index);
                    if best.len() < wanted {
                        best.push(rank);
                    } else if let Some(mut worst) = best.peek_mut()
                        && rank < *worst
                    {
                        *worst = rank;
                    }
                }
                let items = best
                    .into_sorted_vec()
                    .into_iter()
                    .skip(offset)
                    .map(|(_, index)| item(&media[index]))
                    .collect();
                (total, items)
            } else {
                let mut filtered: Vec<&Media> = media.iter().filter(|file| matches(file)).collect();
                let total = filtered.len();
                if offset < total {
                    filtered.sort_by_key(|file| std::cmp::Reverse(file.taken()));
                }
                let items = filtered
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(item)
                    .collect();
                (total, items)
            }
        }
        let (total, items) = match album_set {
            None => select_page(media, offset, limit, eligible, item),
            Some(set) => {
                // Reuse one lowercase buffer per album query for ASCII
                // paths; retain full contextual Unicode lowercase semantics.
                let mut lowercase = String::new();
                select_page(
                    media,
                    offset,
                    limit,
                    |file| {
                        eligible(file)
                            && if file.path.is_ascii() {
                                lowercase.clear();
                                lowercase.push_str(&file.path);
                                lowercase.make_ascii_lowercase();
                                set.contains(lowercase.as_str())
                            } else {
                                set.contains(&file.path.to_lowercase())
                            }
                    },
                    item,
                )
            }
        };

        BrowsePage {
            items,
            total,
            offset,
            limit,
            albums: albums.clone(),
        }
    }

    pub fn view(&self) -> Flow {
        let source = match &self.devices {
            Devices::Unavailable { reason } => Source::Unavailable {
                reason: reason.clone(),
            },
            Devices::Listed(devices) if devices.is_empty() => Source::Missing,
            Devices::Listed(devices) => Source::Listed {
                devices: devices.clone(),
                chosen: self.shown().cloned(),
            },
        };

        // Without a folder, everything the phone has is new.
        let none = HashSet::new();
        let (takes, keys, metadata_keys) = match self.folder.facts() {
            Some(facts) => (facts.settings.takes, &facts.keys, &facts.metadata_keys),
            None => (Takes::Everything, &none, &none),
        };

        let roll = self
            .phone
            .as_ref()
            .and_then(|phone| phone.roll.as_ref())
            .map(|roll| match roll {
                Roll::Reading {
                    seen,
                    announced,
                    failed,
                    ..
                } => RollView::Reading {
                    seen: *seen,
                    latest: announced.last().cloned(),
                    failed: failed.clone(),
                },
                Roll::Done {
                    media,
                    albums,
                    album_paths,
                } => {
                    let album_set = self.album_filter.and_then(|id| album_paths.get(&id));
                    let all = Batch::of(new(media, takes, self.range, &HashSet::new()).filter(
                        |file| album_set.is_none_or(|set| set.contains(&file.path.to_lowercase())),
                    ));
                    let fresh = Batch::of(new(media, takes, self.range, keys).filter(|file| {
                        album_set.is_none_or(|set| set.contains(&file.path.to_lowercase()))
                    }));
                    let metadata = self
                        .folder
                        .facts()
                        .filter(|facts| fills_metadata(facts.settings.metadata))
                        .map(|_| {
                            let none = HashSet::new();
                            Batch::of(new(media, takes, self.range, &none).filter(|file| {
                                album_set.is_none_or(|set| set.contains(&file.path.to_lowercase()))
                                    && keys.contains(&key(file))
                                    && !metadata_keys.contains(&key(file))
                            }))
                        })
                        .unwrap_or_default();
                    let kinds = media_counts(media, self.range, &HashSet::new());
                    let new_kinds = media_counts(media, self.range, keys);
                    let support = media
                        .first()
                        .map(|file| file.classification.support)
                        .unwrap_or_default();

                    RollView::Done {
                        all,
                        new: fresh,
                        metadata,
                        kinds,
                        new_kinds,
                        support,
                        albums: albums.clone(),
                        selected_album: self.album_filter,
                    }
                }
            });

        Flow {
            source,
            folder: match &self.folder {
                Folder::Unset { suggested } => FolderView::Unset {
                    suggested: suggested.as_deref().map(shorten),
                },
                Folder::Opening(_) => FolderView::Opening,
                Folder::Broken { path, reason } => FolderView::Broken {
                    path: shorten(path),
                    reason: reason.clone(),
                },
                Folder::Known { path, facts } => FolderView::Known {
                    path: shorten(path),
                    frozen: !facts.keys.is_empty(),
                    last_import: facts.last,
                    free: facts.free,
                    network: facts.network,
                    layout: facts.settings.layout.clone(),
                    naming: example(&facts.settings.layout),
                    takes: facts.settings.takes,
                    metadata: facts.settings.metadata,
                    export_format: facts.settings.export_format,
                },
            },
            roll,
            run: self.run.clone(),
            range: self.range,
            allow_wifi: self.allow_wifi,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::key;

    #[test]
    fn a_batch_tells_kinds_apart_and_names_the_newest_prints() {
        let file = |path: &str, live_video: bool, second| Media {
            path: path.into(),
            size: 10,
            mtime: chrono::DateTime::from_timestamp(second, 0)
                .unwrap()
                .naive_utc(),
            still: live_video.then(chrono::NaiveDateTime::default),
            classification: MediaClassification::default(),
            metadata: MediaMetadata::default(),
        };
        let media = [
            file("/DCIM/100APPLE/IMG_0001.HEIC", false, 1),
            file("/DCIM/100APPLE/IMG_0001.MOV", true, 5),
            file("/DCIM/100APPLE/IMG_0002.MOV", false, 3),
            file("/DCIM/100APPLE/IMG_0003.JPG", false, 4),
            file("/DCIM/100APPLE/IMG_0004.JPG", false, 2),
        ];

        assert_eq!(
            Batch::of(&media),
            Batch {
                files: 5,
                bytes: 50,
                videos: 1,
                clips: 1,
                kinds: MediaCounts {
                    standard: 3,
                    live_videos: 1,
                    videos: 1,
                    ..MediaCounts::default()
                },
                // The clip is newest of all, and is not a print.
                newest: vec![
                    "/DCIM/100APPLE/IMG_0003.JPG".into(),
                    "/DCIM/100APPLE/IMG_0002.MOV".into(),
                    "/DCIM/100APPLE/IMG_0004.JPG".into(),
                ],
            }
        );
    }

    fn when(text: &str) -> chrono::NaiveDateTime {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn seven_days_is_today_and_the_six_before_it() {
        let range = Range::Last { days: 7 };

        // `takes` asks the clock too: a run across midnight is tried again.
        loop {
            let today = chrono::Local::now().date_naive();
            let answers = [
                range.takes(today),
                range.takes(today - chrono::Duration::days(6)),
                range.takes(today - chrono::Duration::days(7)),
            ];

            if chrono::Local::now().date_naive() == today {
                assert_eq!(answers, [true, true, false]);
                break;
            }
        }
    }

    #[test]
    fn a_layout_names_a_file() {
        let mtime = when("2026-09-02 15:04:11");

        assert_eq!(
            render("{mtime:%Y-%m-%d_%H-%M-%S}_{name}", "IMG_0001.HEIC", mtime),
            "2026-09-02_15-04-11_IMG_0001.HEIC"
        );
        assert_eq!(
            render("{mtime:%Y}/{mtime:%m}/{name}", "IMG_0001.HEIC", mtime),
            "2026/09/IMG_0001.HEIC"
        );
        assert_eq!(render("{name}", "IMG_0001.HEIC", mtime), "IMG_0001.HEIC");
    }

    #[test]
    fn a_layout_we_do_not_understand_does_not_break_the_import() {
        let mtime = when("2026-09-02 15:04:11");

        // An unknown token disappears; a brace with no closer is just text.
        assert_eq!(
            render("{nonsense}_{name}", "IMG_1.MOV", mtime),
            "_IMG_1.MOV"
        );
        assert_eq!(render("{unclosed", "IMG_1.MOV", mtime), "{unclosed");
        assert_eq!(render("", "IMG_1.MOV", mtime), "");
    }

    /// chrono panics on a specifier it cannot parse, and %z and its kin ask a
    /// naive time for an offset it has not got. Either would take the app
    /// down, since render runs under the lock every other thread needs.
    #[test]
    fn a_layout_we_cannot_print_does_not_take_the_app_down() {
        let mtime = when("2026-09-02 15:04:11");

        for bad in ["%Q", "%", "%Y%", "%E", "%z", "%:z", "%#z", "%+"] {
            assert_eq!(render(&format!("{{mtime:{bad}}}"), "IMG_1.HEIC", mtime), "");
            assert_eq!(
                check_layout(&format!("{{mtime:{bad}}}_{{name}}")),
                Err("A {mtime:…} in this pattern gives no date. Use codes like %Y, %m and %d.")
            );
        }

        assert_eq!(
            render("{mtime:%Y}-{mtime:%Q}-{name}", "IMG_1.HEIC", mtime),
            "2026--IMG_1.HEIC"
        );
    }

    #[test]
    fn a_folder_only_keeps_a_pattern_that_names_a_file_inside_it() {
        assert_eq!(check_layout(&default_layout()), Ok(()));
        assert_eq!(check_layout("{mtime:%Y}/{mtime:%m}/{name}"), Ok(()));
        assert_eq!(check_layout("{album}/{name}"), Ok(()));

        // A name every file shares.
        for same in ["{nonsense}", "{{name}}", "", "{mtime:%Y}"] {
            assert_eq!(
                check_layout(same),
                Err("Add {name}. Without it, every file gets the same name."),
                "{same}"
            );
        }

        // Braces that print nothing.
        for unknown in ["{mtime}_{name}", "{nonsense}_{name}", "{name:upper}_{name}"] {
            assert_eq!(
                check_layout(unknown),
                Err("Only {name}, {album} and {mtime:…} work between braces."),
                "{unknown}"
            );
        }

        // Out of the folder, or no file at all.
        for outside in ["/Users/me/{name}", "../{name}", "{mtime:%Y}/{name}/"] {
            assert_eq!(
                check_layout(outside),
                Err("The pattern must name a file inside this folder."),
                "{outside}"
            );
        }
    }

    /// A folder moves between machines with its layout, so a name Windows
    /// cannot hold is refused on a Mac too.
    #[test]
    fn a_folder_only_keeps_a_pattern_windows_can_hold() {
        for windows in [
            "{mtime:%H:%M}_{name}",
            "{mtime:%Y}\\{name}",
            "CON/{name}",
            "nul.txt/{name}",
            "{mtime:%Y}./{name}",
            "{mtime:%Y} /{name}",
            "why?_{name}",
        ] {
            assert_eq!(
                check_layout(windows),
                Err(
                    "This name would not work on Windows. Leave out < > : \" | ? * \\ and names like CON."
                ),
                "{windows}"
            );
        }

        assert_eq!(check_layout("CONTACTS/{name}"), Ok(()));
        assert_eq!(check_layout("{mtime:%Y-%m-%d %H.%M}_{name}"), Ok(()));
    }

    #[test]
    fn a_folder_can_leave_one_half_of_the_camera_roll_behind() {
        let mut state = state(vec![phone("a")]);

        open(&mut state, folder(HashSet::new()));

        let file = |path: &str, live_video: bool, second| Media {
            path: path.into(),
            size: 1,
            mtime: chrono::DateTime::from_timestamp(second, 0)
                .unwrap()
                .naive_utc(),
            still: live_video.then(|| {
                chrono::DateTime::from_timestamp(second, 0)
                    .unwrap()
                    .naive_utc()
            }),
            classification: MediaClassification::default(),
            metadata: MediaMetadata::default(),
        };

        // A Live Photo (its still and its clip), a film, a photo, and a screenshot.
        read(
            &mut state,
            vec![
                file("/DCIM/100APPLE/IMG_0001.HEIC", false, 1),
                file("/DCIM/100APPLE/IMG_0001.MOV", true, 5),
                file("/DCIM/100APPLE/IMG_0002.MOV", false, 4),
                file("/DCIM/100APPLE/IMG_0003.HEIC", false, 3),
                file("/DCIM/100APPLE/IMG_0004.PNG", false, 2),
            ],
        );

        for (takes, files) in [
            (Takes::Everything, 5),
            (Takes::NoLiveVideos, 4),
            (Takes::Photos, 3),
            (Takes::Videos, 1),
            (Takes::NoScreenshots, 4),
        ] {
            state.set_takes(takes);
            assert_eq!(fresh(&state).files, files);
        }
        assert!(fresh(&state).newest[0].ends_with("IMG_0002.MOV"));
    }

    /// A folder that skipped Live Photo videos was answering this question
    /// before it had a name.
    #[test]
    fn a_folder_that_has_never_said_takes_everything() {
        assert!(matches!(Takes::read(""), Takes::Everything));
        assert!(matches!(Takes::read("nonsense"), Takes::Everything));
        assert!(matches!(Takes::read("photos"), Takes::Photos));
        assert!(matches!(
            Takes::read(Takes::NoLiveVideos.stored()),
            Takes::NoLiveVideos
        ));
    }

    /// Two days typed as a range are both in it.
    /// It is worked out under the lock: a panic there takes the app with it.
    #[test]
    fn the_longest_range_reaches_back_without_overflowing() {
        assert!(Range::Last { days: u32::MAX }.takes(chrono::NaiveDate::MIN));
    }

    #[test]
    fn a_range_between_two_days_takes_both() {
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 9, d).unwrap();
        let range = Range::Between {
            from: day(4),
            to: day(11),
        };

        assert!(range.takes(day(4)));
        assert!(range.takes(day(11)));
        assert!(!range.takes(day(3)));
        assert!(!range.takes(day(12)));
    }

    /// A run that ended changed what is new. What was new before it would
    /// offer to import what was just imported.
    #[test]
    fn a_run_that_ended_counts_again() {
        let one = media("/DCIM/100APPLE/IMG_0001.HEIC", 1);
        let two = media("/DCIM/100APPLE/IMG_0002.HEIC", 1);

        let mut state = state(vec![phone("a")]);
        open(&mut state, folder(HashSet::new()));
        read(&mut state, vec![one.clone(), two.clone()]);
        assert!(state.start_import().is_some());

        state.copied(
            finished(),
            Path::new("/tmp/x"),
            Ok(folder(HashSet::from([key(&one), key(&two)]))),
        );
        assert_eq!(fresh(&state).files, 0);
    }

    /// A folder not yet imported into holds its settings only in memory. The
    /// read says what rollport-library.db holds; the settings are the person's.
    #[test]
    fn checking_again_keeps_the_settings_the_person_set() {
        let mut state = state(vec![phone("a")]);
        open(&mut state, folder(HashSet::new()));
        state.set_takes(Takes::Photos);

        state.rescan();
        state.reread(Path::new("/tmp/x"), Ok(folder(HashSet::new())));
        assert!(matches!(
            state.view().folder,
            FolderView::Known {
                takes: Takes::Photos,
                ..
            }
        ));
    }

    fn phone(udid: &str) -> Device {
        Device::Ready {
            udid: udid.into(),
            name: "iPhone".into(),
            version: "26.1".into(),
        }
    }

    fn waiting(udid: &str, need: Need) -> Device {
        Device::Waiting {
            udid: udid.into(),
            need,
        }
    }

    /// These devices listed, as the watcher lands them.
    fn state(devices: Vec<Device>) -> State {
        let mut state = State::new();
        state.devices(Devices::Listed(devices));
        state
    }

    fn listed(devices: Vec<Device>) -> Devices {
        Devices::Listed(devices)
    }

    /// The ticket of the reading that is waited for.
    fn ticket(state: &State) -> u64 {
        match state.phone.as_ref().and_then(|phone| phone.roll.as_ref()) {
            Some(Roll::Reading { ticket, .. }) => *ticket,
            _ => panic!("no reading is waited for"),
        }
    }

    /// The reading that is waited for lands with this camera roll.
    fn read(state: &mut State, media: Vec<Media>) {
        let ticket = ticket(state);
        state.roll_read(ticket, Ok(media));
    }

    fn on(state: &State) -> Option<&str> {
        state.phone.as_ref().map(|phone| phone.udid.as_str())
    }

    /// A copy of one new file into /tmp/x, from the phone we are on.
    fn start(state: &mut State) -> Arc<AtomicBool> {
        open(state, folder(HashSet::new()));
        read(state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);
        state.start_import().expect("the copy should start").cancel
    }

    fn finished() -> Report {
        Report {
            imported: 12,
            updated: 0,
            bytes: 1,
            seconds: 1,
            end: End::Done,
            trouble: None,
            newest: Vec::new(),
            udid: "a".into(),
        }
    }

    /// What the window is told is new.
    fn fresh(state: &State) -> Batch {
        match state.view().roll {
            Some(RollView::Done { new, .. }) => new,
            _ => panic!("the camera roll has not been read"),
        }
    }

    fn stopped(cancel: &AtomicBool) -> bool {
        cancel.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn a_locked_phone_is_not_preferred_over_a_ready_one() {
        let state = state(vec![waiting("locked", Need::Unlock), phone("ready")]);

        assert_eq!(on(&state), Some("ready"));
    }

    #[test]
    fn unplugging_the_chosen_phone_falls_back_to_what_is_left() {
        let mut state = state(vec![phone("a"), phone("b")]);
        assert!(state.choose_device("b".into()).0.is_some());
        assert_eq!(on(&state), Some("b"));

        assert!(state.devices(listed(vec![phone("a")])).0.is_some());
        assert_eq!(on(&state), Some("a"));
    }

    /// Check again, or another phone: the old walk cannot land (it would
    /// show a's camera roll as b's), is told to stop at its next hundred
    /// files, and its failure is not tried again.
    #[test]
    fn a_walk_nobody_waits_for_cannot_land_and_is_told_to_stop() {
        let leaves: [fn(&mut State); 2] = [
            |state| {
                state.rescan();
            },
            |state| {
                state.choose_device("b".into());
            },
        ];

        for leave in leaves {
            let mut state = state(vec![phone("a"), phone("b")]);
            let old = ticket(&state);
            leave(&mut state);

            assert!(!state.roll_seen(old, 100, None));
            assert!(!state.roll_read(old, Err("the phone is locked".into())));
            assert!(!state.roll_read(old, Ok(Vec::new())));
            assert!(!matches!(state.view().roll, Some(RollView::Done { .. })));
            assert!(state.reading(ticket(&state)).is_some());
        }
    }

    /// While the walk runs, the photos it has announced are the only ones the
    /// window may ask thumbnails of, so every one of them is kept.
    #[test]
    fn a_walk_keeps_every_photo_it_announced() {
        let mut state = state(vec![phone("a")]);
        let ticket = ticket(&state);

        // A hundred files with no new photo name the same one again.
        for (seen, latest) in [
            (100, Some("/DCIM/1/A.HEIC")),
            (200, None),
            (300, Some("/DCIM/1/A.HEIC")),
            (400, Some("/DCIM/1/B.HEIC")),
        ] {
            assert!(state.roll_seen(ticket, seen, latest.map(String::from)));
        }

        let Some(Roll::Reading { announced, .. }) = state.reading(ticket) else {
            panic!("the walk should still be running");
        };

        assert_eq!(announced, &["/DCIM/1/A.HEIC", "/DCIM/1/B.HEIC"]);
    }

    /// The window states what the next run will do. What the last one did
    /// cannot stay in front of that once the question has changed.
    #[test]
    fn looking_again_puts_the_last_run_away() {
        let mut state = state(vec![phone("a")]);
        read(&mut state, Vec::new());
        state.run = Some(Run::Finished(finished()));

        assert!(state.rescan().0.is_some());
        assert!(state.run.is_none());
    }

    #[test]
    fn a_running_copy_is_not_replaced_behind_its_back() {
        let mut state = state(vec![phone("a"), phone("b")]);
        start(&mut state);

        assert!(state.start_import().is_none());
        assert_eq!(state.choose_device("b".into()).0, None);
        assert_eq!(state.rescan(), (None, None));
        assert_eq!(state.choose_destination("/tmp/y".into()), None);
        state.set_range(Range::Last { days: 7 });
        assert_eq!(state.set_takes(Takes::Photos), None);
        assert_eq!(state.set_layout("{name}".into()), Ok(None));

        // Every one of those used to drop the job, and with it the only handle
        // that can stop the four workers still reading the phone.
        assert!(matches!(
            &state.run,
            Some(Run::Copying {
                progress: Progress { total: 1, .. },
                ..
            })
        ));
        assert_eq!(on(&state), Some("a"));
        assert!(matches!(state.view().roll, Some(RollView::Done { .. })));
        assert!(state.range == Range::Everything);
        let settings = &state.folder.facts().expect("the folder is open").settings;
        assert!(matches!(settings.takes, Takes::Selection(_)));
        assert_eq!(settings.layout, default_layout());
    }

    #[test]
    fn unplugging_a_phone_forgets_what_its_camera_roll_said() {
        let mut state = state(vec![phone("a")]);
        let ticket = ticket(&state);
        assert!(state.roll_read(ticket, Err("device socket io failed".into())));

        // Replugging must look again rather than show the old failure for ever.
        state.devices(listed(vec![]));
        assert!(state.phone.is_none());
        assert!(state.devices(listed(vec![phone("a")])).0.is_some());
    }

    #[test]
    fn nothing_is_importable_without_a_phone_a_folder_and_something_new() {
        let mut state = state(vec![]);
        assert!(state.start_import().is_none());

        state.devices(listed(vec![waiting("a", Need::Unlock)]));
        assert!(state.start_import().is_none());

        let file = media("/DCIM/100APPLE/IMG_0001.HEIC", 1);
        state.devices(listed(vec![phone("a")]));
        read(&mut state, vec![file.clone()]);
        assert!(state.start_import().is_none());

        let mut facts = folder(HashSet::from([key(&file)]));
        facts.metadata_keys.insert(key(&file));
        open(&mut state, facts);
        assert!(state.start_import().is_none());

        state.reread(Path::new("/tmp/x"), Ok(folder(HashSet::new())));
        let import = state.start_import().expect("the copy should start");
        assert_eq!((import.udid.as_str(), import.media.len()), ("a", 1));
        assert!(state.copying());
    }

    /// The phone being copied has left, or usbmuxd has: four workers would
    /// spend three goes and a timeout on every file that is left.
    #[test]
    fn a_copy_stops_when_its_phone_goes() {
        for gone in [
            listed(vec![phone("b")]),
            Devices::Unavailable {
                reason: "usbmuxd is unreachable".into(),
            },
        ] {
            let mut state = state(vec![phone("a"), phone("b")]);
            let cancel = start(&mut state);

            state.devices(gone);
            assert!(stopped(&cancel));
            assert!(state.phone.is_none());
        }
    }

    #[test]
    fn a_copy_whose_phone_left_says_so() {
        let ended = |unplug: bool, report: Report| {
            let mut state = state(vec![phone("a")]);
            start(&mut state);
            if unplug {
                state.devices(listed(vec![]));
            }
            state.copied(report, Path::new("/tmp/x"), Ok(folder(HashSet::new())));
            match &state.run {
                Some(Run::Finished(report)) => (report.end.clone(), report.trouble.is_some()),
                _ => panic!("the run did not finish"),
            }
        };
        let stopped = Report {
            end: End::Stopped,
            ..finished()
        };
        let lost = Report {
            trouble: Some(Trouble {
                failed: 3,
                name: "IMG_0001.HEIC".into(),
                reason: "the device is gone".into(),
            }),
            ..finished()
        };
        let full = Report {
            end: End::Full,
            ..finished()
        };

        assert!(matches!(
            ended(true, stopped.clone()),
            (End::Unplugged, false)
        ));
        assert!(matches!(ended(true, lost.clone()), (End::Unplugged, false)));
        assert!(matches!(ended(true, finished()), (End::Done, false)));
        assert!(matches!(ended(true, full), (End::Full, false)));
        // What the folder said is the news, not the cable.
        let failed = Report {
            end: End::Failed {
                reason: "the disk is gone".into(),
            },
            ..lost.clone()
        };
        assert!(matches!(ended(true, failed), (End::Failed { .. }, true)));
        assert!(matches!(ended(false, stopped), (End::Stopped, false)));
        assert!(matches!(ended(false, lost), (End::Done, true)));
    }

    /// A copy of phone a whose cable came out, as it lands.
    fn pulled(state: &mut State, end: End) {
        start(state);
        state.devices(listed(vec![]));
        state.copied(
            Report { end, ..finished() },
            Path::new("/tmp/x"),
            Ok(folder(HashSet::new())),
        );
    }

    fn reported(state: &State) -> bool {
        matches!(state.run, Some(Run::Finished(_)))
    }

    /// Another phone would put a report that left some away unseen, so it
    /// waits to be chosen; once chosen, the report goes.
    #[test]
    fn another_phone_waits_while_a_report_waits_for_its_own() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);

        state.devices(listed(vec![phone("b")]));
        assert_eq!(on(&state), None);
        assert!(reported(&state));
        assert!(matches!(
            state.view().source,
            Source::Listed { chosen: None, .. }
        ));

        state.choose_device("b".into());
        assert_eq!(on(&state), Some("b"));
        assert!(!reported(&state));
    }

    /// A report of a run that did all of it waits for nothing.
    #[test]
    fn another_phone_puts_a_finished_report_away() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Done);

        state.devices(listed(vec![phone("b")]));
        assert_eq!(on(&state), Some("b"));
        assert!(!reported(&state));
    }

    /// The report's phone back, but locked: the window is about it, not about
    /// another phone that is ready.
    #[test]
    fn a_report_shows_its_own_phone_while_it_waits() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);

        state.devices(listed(vec![phone("b"), waiting("a", Need::Unlock)]));
        assert_eq!(on(&state), None);
        assert!(matches!(
            state.view().source,
            Source::Listed { chosen: Some(Device::Waiting { ref udid, .. }), .. } if udid == "a"
        ));
    }

    /// The phone back and read soon after it left: the copy goes on by itself,
    /// once. Long after, it waits for Continue.
    #[test]
    fn a_phone_back_soon_continues_by_itself() {
        let mut soon = state(vec![phone("a")]);
        pulled(&mut soon, End::Stopped);

        soon.devices(listed(vec![phone("a")]));
        read(&mut soon, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);
        assert!(soon.auto_resume());
        assert!(!soon.auto_resume());

        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);
        state.unplugged_at = std::time::Instant::now().checked_sub(RESUME_WITHIN);

        state.devices(listed(vec![phone("a")]));
        read(&mut state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);
        assert!(!state.auto_resume());
        assert!(reported(&state));
    }

    #[test]
    fn the_report_phone_is_taken_first() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);

        state.devices(listed(vec![phone("b"), phone("a")]));
        assert_eq!(on(&state), Some("a"));
        assert!(reported(&state));
    }

    /// Its Continue is the next run, once the camera roll is read again.
    #[test]
    fn a_run_that_left_some_keeps_its_report_when_its_phone_is_back() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);

        state.devices(listed(vec![waiting("a", Need::Unlock)]));
        assert!(reported(&state));
        state.devices(listed(vec![phone("a")]));
        read(&mut state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);

        assert!(matches!(
            state.run,
            Some(Run::Finished(Report {
                end: End::Unplugged,
                ..
            }))
        ));
        assert!(state.start_import().is_some());
    }

    #[test]
    fn a_run_that_did_all_of_it_is_over_when_its_phone_is_read_again() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Done);

        state.devices(listed(vec![phone("a")]));
        assert!(reported(&state));
        read(&mut state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);
        assert!(!reported(&state));
    }

    fn folder_of(state: &State, udid: &str) -> Option<PathBuf> {
        state.folders.get(&phone_key(udid)).cloned()
    }

    /// Choosing a folder while on a phone, or importing, pairs them.
    #[test]
    fn a_phone_keeps_the_folder_it_imports_into() {
        let mut state = state(vec![phone("a")]);
        open(&mut state, folder(HashSet::new()));
        assert_eq!(folder_of(&state, "a"), Some("/tmp/x".into()));

        state.choose_destination("/tmp/y".into());
        assert_eq!(folder_of(&state, "a"), Some("/tmp/y".into()));
    }

    #[test]
    fn taking_a_phone_opens_its_folder() {
        let mut state = state(vec![phone("a"), phone("b")]);
        open(&mut state, folder(HashSet::new()));
        state.folders.insert(phone_key("b"), "/tmp/b".into());

        assert_eq!(state.choose_device("b".into()).1, Some("/tmp/b".into()));
        assert!(matches!(&state.folder, Folder::Opening(path) if path == Path::new("/tmp/b")));

        // Back to a: its folder again.
        state.opened(Path::new("/tmp/b"), Ok(folder(HashSet::new())));
        assert_eq!(state.choose_device("a".into()).1, Some("/tmp/x".into()));
    }

    /// One click for a new iPhone that goes on with the same library; a
    /// choice for a second person's.
    #[test]
    fn a_phone_never_imported_is_offered_the_folder_in_use() {
        let mut state = state(vec![phone("a"), phone("b")]);
        open(&mut state, folder(HashSet::new()));

        assert_eq!(state.choose_device("b".into()).1, None);
        assert!(matches!(
            &state.folder,
            Folder::Unset { suggested: Some(path) } if path == Path::new("/tmp/x")
        ));
    }

    /// The folder remembered from before phones had one is everybody's.
    #[test]
    fn before_any_phone_has_a_folder_the_one_in_use_is_kept() {
        let mut state = state(vec![phone("a"), phone("b")]);
        open(&mut state, folder(HashSet::new()));
        state.folders.clear();

        assert_eq!(state.choose_device("b".into()).1, None);
        assert!(matches!(state.folder, Folder::Known { .. }));
    }

    /// Phones come and go while a copy runs: none of them takes the window,
    /// the folder or the run from it, and when it ends its own phone is
    /// taken first, with its report.
    #[test]
    fn phones_switched_during_a_copy_wait_for_its_end() {
        let mut state = state(vec![phone("a")]);
        state.folders.insert(phone_key("b"), "/tmp/b".into());
        start(&mut state);

        // b arrives, and is chosen: refused.
        assert_eq!(
            state.devices(listed(vec![phone("a"), phone("b")])),
            (None, None)
        );
        assert_eq!(state.choose_device("b".into()), (None, None));
        assert_eq!(on(&state), Some("a"));

        // a's cable comes out, and goes back in, before the copy has wound down.
        state.devices(listed(vec![phone("b")]));
        assert_eq!(
            state.devices(listed(vec![phone("b"), phone("a")])),
            (None, None)
        );
        assert_eq!(on(&state), None);
        assert!(matches!(state.folder, Folder::Known { .. }));

        let (reading, folder) = state.copied(
            Report {
                end: End::Stopped,
                ..finished()
            },
            Path::new("/tmp/x"),
            Ok(folder(HashSet::new())),
        );
        assert_eq!(reading.map(|(udid, _)| udid), Some("a".into()));
        assert_eq!(folder, None);
        assert!(matches!(
            state.run,
            Some(Run::Finished(Report {
                end: End::Unplugged,
                ..
            }))
        ));
    }

    /// Only b is left when the copy of a ends: the report waits for a, and
    /// choosing b takes b with its folder.
    #[test]
    fn a_copy_whose_phone_left_waits_for_it_beside_the_phone_that_stayed() {
        let mut state = state(vec![phone("a"), phone("b")]);
        state.folders.insert(phone_key("b"), "/tmp/b".into());
        start(&mut state);
        state.devices(listed(vec![phone("b")]));

        let (reading, folder) = state.copied(
            Report {
                end: End::Stopped,
                ..finished()
            },
            Path::new("/tmp/x"),
            Ok(folder(HashSet::new())),
        );
        assert_eq!((reading, folder), (None, None));
        assert!(reported(&state));

        let (reading, folder) = state.choose_device("b".into());
        assert_eq!(reading.map(|(udid, _)| udid), Some("b".into()));
        assert_eq!(folder, Some("/tmp/b".into()));
        assert!(state.run.is_none());
    }

    /// The same folder dropped while it opens: two reads, and the second
    /// lands after Options changed it.
    #[test]
    fn a_second_read_of_the_open_folder_keeps_what_changed_since() {
        let mut state = state(vec![phone("a")]);
        open(&mut state, folder(HashSet::new()));
        state.set_takes(Takes::Photos);

        state.opened(Path::new("/tmp/x"), Ok(folder(HashSet::new())));
        assert!(matches!(
            state.folder.facts().map(|facts| facts.settings.takes),
            Some(Takes::Photos)
        ));
    }

    /// Files lost while the phone stayed: once it is back, they are what
    /// Continue fetches.
    #[test]
    fn a_run_that_lost_files_keeps_its_continue_after_a_replug() {
        let mut state = state(vec![phone("a")]);
        start(&mut state);
        let lost = Report {
            trouble: Some(Trouble {
                failed: 1,
                name: "IMG_0001.HEIC".into(),
                reason: "the file vanished".into(),
            }),
            ..finished()
        };
        state.copied(lost, Path::new("/tmp/x"), Ok(folder(HashSet::new())));

        state.devices(listed(vec![]));
        state.devices(listed(vec![phone("a")]));
        read(&mut state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);

        assert!(matches!(
            &state.run,
            Some(Run::Finished(Report {
                trouble: Some(_),
                ..
            }))
        ));
        assert!(state.start_import().is_some());
    }

    /// Read, then locked: the button would start a copy that cannot read.
    #[test]
    fn a_phone_that_locks_after_its_read_cannot_start_an_import() {
        let mut state = state(vec![phone("a")]);
        open(&mut state, folder(HashSet::new()));
        read(&mut state, vec![media("/DCIM/100APPLE/IMG_0001.HEIC", 1)]);

        state.devices(listed(vec![waiting("a", Need::Unlock)]));
        assert!(state.start_import().is_none());
    }

    /// The report waited for a; b is there, and a folder is chosen: the
    /// report goes, b is taken and read, and the folder is b's.
    #[test]
    fn choosing_a_folder_while_a_report_waits_takes_the_phone_there() {
        let mut state = state(vec![phone("a")]);
        pulled(&mut state, End::Stopped);
        state.devices(listed(vec![phone("b")]));
        assert_eq!(on(&state), None);

        assert_eq!(
            state.choose_destination("/tmp/y".into()),
            Some("/tmp/y".into())
        );
        assert_eq!(on(&state), Some("b"));
        assert!(!reported(&state));
        assert_eq!(folder_of(&state, "b"), Some("/tmp/y".into()));
        assert!(matches!(&state.folder, Folder::Opening(path) if path == Path::new("/tmp/y")));
        assert!(state.reading_needed().is_some());
    }

    /// The drive went with the cable: no report to wait behind, so the phone
    /// that is there is taken, and the window can ask for a folder.
    #[test]
    fn a_report_beside_a_broken_folder_waits_for_nothing() {
        let mut state = state(vec![phone("a")]);
        start(&mut state);
        state.devices(listed(vec![]));
        state.copied(
            Report {
                end: End::Stopped,
                ..finished()
            },
            Path::new("/tmp/x"),
            Err("cannot find the folder".into()),
        );

        state.devices(listed(vec![phone("b")]));
        assert_eq!(on(&state), Some("b"));
    }

    /// Two phones, the second one copying. Tapping Trust on the first must
    /// not take the window, or the unplug rule, away from the copy.
    #[test]
    fn a_copy_keeps_its_phone_when_another_becomes_ready() {
        let mut state = state(vec![waiting("a", Need::Trust), phone("b")]);
        assert_eq!(on(&state), Some("b"));
        let cancel = start(&mut state);

        assert_eq!(state.devices(listed(vec![phone("a"), phone("b")])).0, None);
        assert_eq!(on(&state), Some("b"));

        state.devices(listed(vec![phone("a")]));
        assert!(stopped(&cancel));
    }

    #[test]
    fn a_chosen_phone_is_read_once_it_is_trusted() {
        let mut state = state(vec![waiting("a", Need::Trust)]);
        assert_eq!(state.choose_device("a".into()).0, None);
        assert!(state.view().roll.is_none());

        let reading = state.devices(listed(vec![phone("a")])).0;
        assert_eq!(reading, Some(("a".into(), ticket(&state))));
    }

    /// A locked phone fails its walk until it is unlocked. The failure is
    /// shown while it lasts, and goes as soon as a walk gets through.
    #[test]
    fn a_failed_reading_is_tried_again_and_its_failure_clears() {
        let mut state = state(vec![phone("a")]);
        let ticket = ticket(&state);

        assert!(state.roll_read(ticket, Err("the phone is locked".into())));
        assert!(matches!(
            state.view().roll,
            Some(RollView::Reading {
                failed: Some(_),
                ..
            })
        ));

        assert!(state.roll_seen(ticket, 100, None));
        assert!(matches!(
            state.view().roll,
            Some(RollView::Reading {
                seen: 100,
                failed: None,
                ..
            })
        ));
    }

    /// A copy is never put away by a reading: its cancel flag is the only way
    /// to stop it. No path starts a reading during a copy today; this keeps
    /// it so if one does.
    #[test]
    fn a_reading_that_lands_during_a_copy_leaves_the_copy() {
        let mut state = state(vec![phone("a")]);
        start(&mut state);
        state.phone.as_mut().unwrap().roll = None;
        state.reading_needed();
        read(&mut state, Vec::new());
        assert!(state.copying());
    }

    /// Choosing the folder we can already see reads nothing again. One that
    /// broke is read again: the person may have fixed it.
    #[test]
    fn the_same_folder_again_does_nothing_unless_it_is_broken() {
        let mut state = State::new();
        open(&mut state, folder(HashSet::new()));
        assert_eq!(state.choose_destination("/tmp/x".into()), None);
        assert!(matches!(state.folder, Folder::Known { .. }));

        state.reread(Path::new("/tmp/x"), Err("cannot read the folder".into()));
        assert_eq!(
            state.choose_destination("/tmp/x".into()),
            Some("/tmp/x".into())
        );
        assert!(matches!(state.folder, Folder::Opening(_)));
    }

    #[test]
    fn an_open_that_lands_after_another_choice_is_dropped() {
        let mut state = State::new();
        state.choose_destination("/tmp/x".into());
        state.choose_destination("/tmp/y".into());

        state.opened(Path::new("/tmp/x"), Ok(folder(HashSet::new())));
        assert!(matches!(&state.folder, Folder::Opening(path) if path == Path::new("/tmp/y")));
    }

    /// A folder can change its naming layout after an import.
    #[test]
    fn a_layout_can_change_after_the_folder_has_keys() {
        let mut state = State::new();
        open(&mut state, folder(HashSet::new()));
        assert_eq!(
            state.set_layout("{mtime:%Y}/{name}".into()),
            Ok(Some("/tmp/x".into()))
        );

        let mut state = State::new();
        open(
            &mut state,
            folder(HashSet::from([key(&media("/DCIM/a", 1))])),
        );
        assert_eq!(
            state.set_layout("{mtime:%Y}/{name}".into()),
            Ok(Some("/tmp/x".into()))
        );
        assert!(matches!(
            state.view().folder,
            FolderView::Known { frozen: true, .. }
        ));
        assert_eq!(
            state
                .folder
                .facts()
                .map(|facts| facts.settings.layout.clone()),
            Some("{mtime:%Y}/{name}".into())
        );
    }

    /// A phone that became ready while another was copied waits for the end
    /// of the copy: the copy's phone is gone, and it holds the only handle.
    #[test]
    fn a_second_phone_is_taken_after_a_copy_of_the_first_ends() {
        let mut state = state(vec![phone("a"), phone("b")]);
        start(&mut state);

        assert_eq!(state.devices(listed(vec![phone("b")])).0, None);
        assert_eq!(on(&state), None);

        let ended = state.copied(finished(), Path::new("/tmp/x"), Ok(folder(HashSet::new())));
        assert!(ended.0.is_some());
        assert_eq!(on(&state), Some("b"));
    }

    /// A drive pulled out during a copy: the folder step says so.
    #[test]
    fn a_failed_read_after_a_copy_makes_the_folder_broken() {
        let mut state = state(vec![phone("a")]);
        start(&mut state);

        state.copied(
            finished(),
            Path::new("/tmp/x"),
            Err("cannot read the folder".into()),
        );
        assert!(matches!(state.folder, Folder::Broken { .. }));
    }

    fn media(path: &str, size: u64) -> Media {
        Media {
            path: path.into(),
            size,
            mtime: when("2026-09-02 15:04:11"),
            still: None,
            classification: MediaClassification::default(),
            metadata: MediaMetadata::default(),
        }
    }

    #[test]
    fn browse_does_not_expand_missing_album_to_all_media() {
        let mut state = state(vec![phone("a")]);
        let mut favorite = media("/DCIM/100APPLE/A.JPG", 1);
        favorite.classification.favorite = true;
        let outside = media("/DCIM/100APPLE/B.JPG", 2);
        let mut trashed = media("/DCIM/100APPLE/C.JPG", 3);
        trashed.classification.trashed = true;
        let mut live_clip = media("/DCIM/100APPLE/A.MOV", 4);
        live_clip.classification.live_video = true;
        let albums = vec![
            AlbumInfo {
                id: 7,
                name: "Selected".into(),
                count: 1,
            },
            AlbumInfo {
                id: 8,
                name: "Empty".into(),
                count: 0,
            },
        ];
        let album_paths = HashMap::from([
            (7, HashSet::from(["/dcim/100apple/a.jpg".into()])),
            (8, HashSet::new()),
        ]);
        let ticket = ticket(&state);
        state.roll_read_with_albums(
            ticket,
            Ok(vec![favorite, outside, trashed, live_clip]),
            albums.clone(),
            album_paths,
        );

        assert_eq!(state.browse(None, false, 0, 10).total, 2);
        assert_eq!(state.browse(None, true, 0, 10).total, 1);
        let selected = state.browse(Some(7), false, 0, 10);
        assert_eq!(selected.total, 1);
        assert_eq!(selected.items[0].path, "/DCIM/100APPLE/A.JPG");
        assert_eq!(state.browse(Some(8), false, 0, 10).total, 0);

        for favorites_only in [false, true] {
            let stale = state.browse(Some(999), favorites_only, 1, 1000);
            assert_eq!(stale.total, 0);
            assert!(stale.items.is_empty());
            assert_eq!(stale.offset, 1);
            assert_eq!(stale.limit, 200);
            assert_eq!(stale.albums, albums);
            assert_eq!(state.browse(Some(999), favorites_only, 0, 0).limit, 1);
        }
    }

    #[test]
    fn browse_without_snapshot_uses_the_same_bounded_page_metadata() {
        let state = state(vec![]);
        for limit in [0, 60, 999] {
            let page = state.browse(None, false, 17, limit);
            assert_eq!(page.total, 0);
            assert_eq!(page.offset, 17);
            assert_eq!(page.limit, limit.clamp(1, 200));
            assert!(page.items.is_empty());
            assert!(page.albums.is_empty());
        }
    }

    #[test]
    fn browse_album_filter_preserves_ascii_and_unicode_lowercase_membership() {
        let mut state = state(vec![phone("a")]);
        let names = [
            "/DCIM/ΑΒΟΣ.JPG",
            "/DCIM/İ.JPG",
            "/DCIM/한글.JPG",
            "/DCIM/A.JPG",
            "/dcim/b.jpg",
            "/DCIM/NOT.JPG",
        ];
        let files = names
            .iter()
            .enumerate()
            .map(|(i, name)| media(name, i as u64))
            .collect();
        let paths = names[..5].iter().map(|name| name.to_lowercase()).collect();
        let ticket = ticket(&state);
        state.roll_read_with_albums(
            ticket,
            Ok(files),
            vec![AlbumInfo {
                id: 7,
                name: "Synthetic".into(),
                count: 5,
            }],
            HashMap::from([(7, paths)]),
        );
        let page = state.browse(Some(7), false, 0, 60);
        assert_eq!(page.total, 5);
        assert_eq!(
            page.items
                .iter()
                .map(|item| item.path.as_str())
                .collect::<Vec<_>>(),
            names[..5]
        );
    }

    #[test]
    fn browse_shallow_pages_preserve_stable_timestamp_ties_and_filters() {
        for backwards in [false, true] {
            let mut state = state(vec![phone("a")]);
            let mut files = Vec::new();
            let mut album_set = HashSet::new();
            for index in 0..4096 {
                let mut file = media(&format!("/DCIM/{index:04}.JPG"), index as u64);
                let seconds = if backwards {
                    index / 4
                } else {
                    (index * 37) % 113
                };
                file.mtime =
                    when("2026-09-02 15:04:11") + chrono::Duration::seconds(seconds as i64);
                file.classification.favorite = index % 2 == 0;
                file.classification.trashed = index % 31 == 0;
                file.classification.live_video = index % 37 == 0;
                if index % 3 == 0 {
                    album_set.insert(file.path.to_lowercase());
                }
                files.push(file);
            }
            let mut expected = Vec::new();
            for (album, favorites) in [
                (None, false),
                (None, true),
                (Some(7), false),
                (Some(7), true),
            ] {
                let mut rows: Vec<_> = files
                    .iter()
                    .filter(|file| {
                        !file.classification.trashed
                            && !file.is_live_video()
                            && (!favorites || file.classification.favorite)
                            && (album.is_none() || album_set.contains(&file.path.to_lowercase()))
                    })
                    .collect();
                rows.sort_by_key(|file| std::cmp::Reverse(file.taken()));
                expected.push((
                    album,
                    favorites,
                    rows.iter()
                        .map(|file| file.path.clone())
                        .collect::<Vec<_>>(),
                ));
            }
            let ticket = ticket(&state);
            state.roll_read_with_albums(
                ticket,
                Ok(files),
                vec![AlbumInfo {
                    id: 7,
                    name: "Synthetic".into(),
                    count: album_set.len(),
                }],
                HashMap::from([(7, album_set)]),
            );
            for (album, favorites, paths) in expected {
                for offset in [0, 30, 300, 964, 1000, 4096, usize::MAX] {
                    for limit in [0, 60, 200, 999] {
                        let page = state.browse(album, favorites, offset, limit);
                        let bounded = limit.clamp(1, 200);
                        assert_eq!(page.total, paths.len());
                        assert_eq!(page.offset, offset);
                        assert_eq!(page.limit, bounded);
                        assert_eq!(
                            page.items.iter().map(|item| &item.path).collect::<Vec<_>>(),
                            paths.iter().skip(offset).take(bounded).collect::<Vec<_>>()
                        );
                    }
                }
            }
        }
    }

    /// A plain folder at /tmp/x that has taken these files.
    fn folder(keys: HashSet<Key>) -> FolderFacts {
        FolderFacts {
            keys,
            metadata_keys: HashSet::new(),
            last: None,
            free: u64::MAX,
            network: false,
            settings: Settings::default(),
        }
    }

    /// /tmp/x is chosen, and read with these facts.
    fn open(state: &mut State, facts: FolderFacts) {
        state.choose_destination("/tmp/x".into());
        state.opened(Path::new("/tmp/x"), Ok(facts));
    }
}
