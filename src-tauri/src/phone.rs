use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    future::Future,
    io::{BufRead, BufReader, Read, Write},
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use idevice::{
    IdeviceError, IdeviceService,
    afc::{AfcClient, opcode::AfcFopenMode},
    lockdown::LockdownClient,
    pairing_file::PairingFile,
    provider::IdeviceProvider,
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdDevice, UsbmuxdListenEvent},
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::AsyncWriteExt,
    sync::mpsc::UnboundedSender,
    task::{AbortHandle, JoinSet},
};
use tokio_stream::StreamExt;

use crate::{
    Context, follow,
    library::{Library, key, on_network, room},
    said,
    state::{
        AlbumInfo, Batch, Device, Devices, End, ExportFormat, Media, MediaClassification,
        MediaMetadata, MediaSupport, MetadataMode, MetadataSettings, Need, Progress, Report,
        Settings, Trouble, check_name, local, render_with_album,
    },
    with,
};

/// What the camera roll holds: the camera's own files, and what was saved
/// or brought in from elsewhere (GIFs, screenshots, a camera's RAW files from
/// an SD card reader). The CLI took fewer and skipped the rest without a
/// word. Not .aae: an edit's recipe, which only Photos can read.
pub const MEDIA: [&str; 21] = [
    "heic", "heif", "jpg", "jpeg", "png", "bmp", "dng", "mov", "mp4", "m4v", "gif", "tif", "tiff",
    "webp", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2",
];

/// How long one exchange with the phone may take before we call it dead, and
/// how long a person gets to answer the trust prompt. Both are the CLI's
/// numbers, which were earned against real hardware.
const MUX_PATIENCE: Duration = Duration::from_secs(8);
const HANDSHAKE_PATIENCE: Duration = Duration::from_secs(10);
const CONNECT_PATIENCE: Duration = Duration::from_secs(15);
const PATIENCE: Duration = Duration::from_secs(60);
const CLOSE_PATIENCE: Duration = Duration::from_secs(5);
const TRUST: Duration = Duration::from_secs(30);

async fn within_timeout<T, E: std::fmt::Display>(
    timeout: Duration,
    what: &str,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, String> {
    match tokio::time::timeout(timeout, call).await {
        Ok(answered) => answered.doing(what),
        Err(_) => Err(format!("{what}: the iPhone stopped responding")),
    }
}

/// The phone answers, or it does not answer at all. Without a deadline a
/// wedged AFC read hangs the scan or the copy for ever, and the only cure is
/// quitting the app.
async fn within<T, E: std::fmt::Display>(
    what: &str,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, String> {
    within_timeout(PATIENCE, what, call).await
}

static ALLOW_WIFI: AtomicBool = AtomicBool::new(false);
static WIFI_EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn set_allow_wifi(allow: bool) {
    let prev = ALLOW_WIFI.swap(allow, Ordering::Relaxed);
    if prev != allow {
        WIFI_EPOCH.fetch_add(1, Ordering::Relaxed);
    }
}

fn wifi_allowed() -> bool {
    ALLOW_WIFI.load(Ordering::Relaxed)
}

pub struct WalkResult {
    pub media: Vec<Media>,
    pub albums: Vec<AlbumInfo>,
    pub album_paths: HashMap<i64, HashSet<String>>,
}

/// An AFC connection to one phone's filesystem, over usbmuxd.
pub async fn files_of(udid: &str) -> Result<AfcClient, String> {
    let addr = UsbmuxdAddr::from_env_var().doing("bad usbmuxd address")?;

    let mut muxer =
        within_timeout(CONNECT_PATIENCE, "usbmuxd is unreachable", addr.connect(0)).await?;

    // Prefer USB cable whenever present; only allow Wi-Fi when explicitly enabled.
    let listed = within_timeout(
        CONNECT_PATIENCE,
        "the iPhone is no longer connected",
        muxer.get_devices(),
    )
    .await?;

    let allow_wifi = wifi_allowed();
    let device = listed
        .iter()
        .find(|device| device.udid == udid && device.connection_type == Connection::Usb)
        .or_else(|| allow_wifi.then(|| listed.iter().find(|device| device.udid == udid))?)
        .cloned()
        .ok_or_else(|| "the iPhone is no longer connected".to_string())?;

    let provider = device.to_provider(addr, "rollport");

    within_timeout(
        CONNECT_PATIENCE,
        "AFC refused the connection",
        AfcClient::connect(&provider),
    )
    .await
}

const THUMB_CACHE_MAX: usize = 64;

#[derive(Default)]
struct ThumbCache {
    order: VecDeque<String>,
    items: HashMap<String, Vec<u8>>,
}

impl ThumbCache {
    fn get(&mut self, key: &str) -> Option<Vec<u8>> {
        let bytes = self.items.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|existing| existing == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.to_string());
        Some(bytes)
    }

    fn insert(&mut self, key: String, bytes: Vec<u8>) {
        if self.items.contains_key(&key) {
            if let Some(pos) = self.order.iter().position(|existing| existing == &key) {
                self.order.remove(pos);
            }
        } else if self.items.len() >= THUMB_CACHE_MAX
            && let Some(oldest) = self.order.pop_front()
        {
            self.items.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.items.insert(key, bytes);
    }
}

fn thumb_cache() -> &'static Mutex<ThumbCache> {
    static CACHE: OnceLock<Mutex<ThumbCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ThumbCache::default()))
}

type ThumbClientSlot = Arc<tokio::sync::Mutex<Option<AfcClient>>>;

fn thumb_client_slot(udid: &str) -> ThumbClientSlot {
    static CLIENTS: OnceLock<Mutex<HashMap<String, ThumbClientSlot>>> = OnceLock::new();
    let map = CLIENTS.get_or_init(|| Mutex::new(HashMap::new()));
    map.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(udid.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(None)))
        .clone()
}

#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UploadReport {
    pub uploaded: usize,
    pub failed: usize,
    pub bytes: u64,
    pub remote_dir: String,
    pub first_error: Option<String>,
}

/// Upload local PC files to the connected iPhone over AFC.
/// Files are written in CHUNK-sized blocks to avoid holding large videos in memory.
pub async fn upload_files_to_phone(
    udid: &str,
    local_paths: Vec<String>,
    remote_dir: &str,
) -> Result<UploadReport, String> {
    if local_paths.is_empty() {
        return Ok(UploadReport {
            uploaded: 0,
            failed: 0,
            bytes: 0,
            remote_dir: remote_dir.to_string(),
            first_error: None,
        });
    }

    let remote_dir = normalize_remote_dir(remote_dir);
    let mut afc = files_of(udid).await?;
    ensure_remote_dir(&mut afc, &remote_dir).await?;

    let mut uploaded = 0usize;
    let mut failed = 0usize;
    let mut total_bytes = 0u64;
    let mut first_error: Option<String> = None;

    for raw_path in local_paths {
        let local_path = PathBuf::from(&raw_path);
        let Some(file_name) = local_path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        else {
            failed += 1;
            first_error.get_or_insert_with(|| format!("invalid file name: {raw_path}"));
            continue;
        };

        let remote_path = unique_remote_path(&mut afc, &remote_dir, file_name).await;
        match upload_single_file(&mut afc, &local_path, &remote_path).await {
            Ok(written) => {
                uploaded += 1;
                total_bytes += written;
            }
            Err(err) => {
                failed += 1;
                first_error.get_or_insert(err);
                if is_connection_error(first_error.as_deref().unwrap_or_default()) {
                    if let Ok(reconnected) = files_of(udid).await {
                        afc = reconnected;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    Ok(UploadReport {
        uploaded,
        failed,
        bytes: total_bytes,
        remote_dir,
        first_error,
    })
}

fn normalize_remote_dir(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return "/Rollport".to_string();
    }
    let clean: Vec<String> = trimmed
        .split('/')
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .map(crate::state::sanitize_folder_name)
        .collect();
    if clean.is_empty() {
        "/Rollport".to_string()
    } else {
        format!("/{}", clean.join("/"))
    }
}

async fn ensure_remote_dir(afc: &mut AfcClient, remote_dir: &str) -> Result<(), String> {
    let mut current = String::new();
    for segment in remote_dir.trim_start_matches('/').split('/') {
        if segment.is_empty() {
            continue;
        }
        current.push('/');
        current.push_str(segment);
        if afc.get_file_info(&current).await.is_err() {
            let _ = within_timeout(
                CONNECT_PATIENCE,
                "cannot create folder on iPhone",
                afc.mk_dir(&current),
            )
            .await;
        }
    }
    Ok(())
}

async fn unique_remote_path(afc: &mut AfcClient, remote_dir: &str, file_name: &str) -> String {
    let (stem_part, ext_part) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (file_name, None),
    };

    for n in 0usize..10_000 {
        let candidate_name = if n == 0 {
            file_name.to_string()
        } else if let Some(ext) = ext_part {
            format!("{stem_part}_{n}.{ext}")
        } else {
            format!("{stem_part}_{n}")
        };
        let candidate = format!("{remote_dir}/{candidate_name}");
        if afc.get_file_info(&candidate).await.is_err() {
            return candidate;
        }
    }

    format!("{remote_dir}/{file_name}")
}

async fn upload_single_file(
    afc: &mut AfcClient,
    local_path: &Path,
    remote_path: &str,
) -> Result<u64, String> {
    use tokio::io::AsyncReadExt;

    let mut source = tokio::fs::File::open(local_path)
        .await
        .doing("cannot open local file")?;
    let mut handle = within_timeout(
        CONNECT_PATIENCE,
        "cannot create file on iPhone",
        afc.open(remote_path, AfcFopenMode::WrOnly),
    )
    .await?;

    let write_res: Result<u64, String> = async {
        let mut buf = vec![0u8; CHUNK];
        let mut written = 0u64;
        loop {
            let n = source
                .read(&mut buf)
                .await
                .doing("cannot read local file")?;
            if n == 0 {
                break;
            }
            within(
                "cannot write file to iPhone",
                handle.write_entire(&buf[..n]),
            )
            .await?;
            written += n as u64;
        }
        Ok(written)
    }
    .await;

    let closed = within_timeout(
        CLOSE_PATIENCE,
        "cannot close file on iPhone",
        handle.close(),
    )
    .await;
    let written = write_res?;
    closed?;
    Ok(written)
}

/// The phone's own thumbnail of one camera-roll file: a JPEG iOS keeps ready,
/// about 80 KB. On an iPhone 12 Pro Max with iOS 27, 5703 of 5770 files had
/// one; the newest few may not yet, and a Live Photo's clip never does.
pub async fn thumbnail(udid: &str, path: &str) -> Result<Vec<u8>, String> {
    let cache_key = format!("{udid}{path}");
    if let Some(cached) = thumb_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&cache_key)
    {
        return Ok(cached);
    }

    let place = format!("/PhotoData/Thumbnails/V2{path}/5005.JPG");
    let slot = thumb_client_slot(udid);
    let mut guard = slot.lock().await;

    let mut last_error = String::new();
    for attempt in 0..2 {
        let afc = match &mut *guard {
            Some(client) => client,
            None => match files_of(udid).await {
                Ok(client) => guard.insert(client),
                Err(err) => {
                    last_error = err;
                    break;
                }
            },
        };

        // The descriptor borrows the client until it is explicitly closed.
        // Finish the whole exchange before resetting the connection slot.
        let transfer = match within_timeout(
            CONNECT_PATIENCE,
            "no thumbnail",
            afc.open(&place, AfcFopenMode::RdOnly),
        )
        .await
        {
            Ok(mut file) => {
                let read = within("cannot read the thumbnail", file.read_entire()).await;
                // idevice asserts when an open file is dropped without being closed:
                // a panic in a dev build, a leaked descriptor in the one we ship.
                let closed =
                    within_timeout(CLOSE_PATIENCE, "cannot close the thumbnail", file.close())
                        .await;
                match (read, closed) {
                    (Ok(jpeg), Ok(())) => Ok(jpeg),
                    (Err(err), _) | (Ok(_), Err(err)) => Err(err),
                }
            }
            Err(err) => {
                // Missing thumbnail on a healthy connection should not force a reconnect.
                if !is_connection_error(&err) {
                    return Err(err);
                }
                Err(err)
            }
        };

        match transfer {
            Ok(jpeg) => {
                thumb_cache()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(cache_key, jpeg.clone());
                return Ok(jpeg);
            }
            Err(err) => {
                last_error = err;
                *guard = None;
                if attempt == 0 {
                    continue;
                }
            }
        }
    }

    Err(last_error)
}

fn is_connection_error(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    lower.contains("stopped responding")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("broken pipe")
        || lower.contains("connection")
        || lower.contains("reset")
        || lower.contains("eof")
        || lower.contains("usbmuxd")
        || lower.contains("disconnected")
        || lower.contains("no longer connected")
}

const SKIP_EXTENSIONS: [&str; 10] = [
    "aae", "plist", "thm", "json", "txt", "xml", "db", "sqlite", "log", "ini",
];

/// Every local photo and video exposed by AFC, with what it weighs and when it
/// was taken. /DCIM is the ordinary camera roll; newer iOS versions also keep
/// local Photos assets under /PhotoData/CPLAssets.
pub async fn walk_with_albums(
    app: &AppHandle,
    udid: &str,
    ticket: u64,
) -> Result<WalkResult, String> {
    let mut afc = files_of(udid).await?;

    let mut media = Vec::new();
    let mut latest = None;

    walk_media_root(
        &mut afc,
        "/DCIM",
        app,
        ticket,
        &mut media,
        &mut latest,
        false,
    )
    .await?;

    // These are real local files, but they are not under /DCIM. The database
    // only annotates them when available; the AFC walk remains the source of
    // truth even on an iOS version with a different Photos schema.
    walk_media_root(
        &mut afc,
        "/PhotoData/CPLAssets",
        app,
        ticket,
        &mut media,
        &mut latest,
        true,
    )
    .await?;

    let mut albums = Vec::new();
    let mut album_paths = HashMap::new();
    if let Some(database) = photo_database(&mut afc, udid).await {
        classify_media(&mut media, &database.rows, database.support);
        // Portrait renders are supplementary; a transient read failure there
        // must not discard the whole camera roll walk and force a full rescan.
        if let Err(reason) = add_portrait_renders(&mut afc, &mut media, &database.rows).await {
            eprintln!("skipping portrait renders: {reason}");
        }
        albums = database.albums;
        album_paths = database.album_paths;
    }

    mark_live_videos(&mut media);

    // Filter album counts to files that actually exist locally on the phone.
    let existing_paths: HashSet<String> = media.iter().map(|m| m.path.to_lowercase()).collect();
    album_paths.retain(|_, set| {
        set.retain(|p| existing_paths.contains(p));
        !set.is_empty()
    });
    for album in &mut albums {
        album.count = album_paths.get(&album.id).map_or(0, HashSet::len);
    }
    albums.retain(|album| album.count > 0);
    albums.sort_by_key(|a| a.name.to_lowercase());

    Ok(WalkResult {
        media,
        albums,
        album_paths,
    })
}

async fn walk_media_root(
    afc: &mut AfcClient,
    root: &str,
    app: &AppHandle,
    ticket: u64,
    media: &mut Vec<Media>,
    latest: &mut Option<String>,
    optional_root: bool,
) -> Result<(), String> {
    let mut pending = vec![root.to_string()];

    while let Some(directory) = pending.pop() {
        let names = match within("cannot read the camera roll", afc.list_dir(&directory)).await {
            Ok(names) => names,
            Err(_) if optional_root && directory == root => return Ok(()),
            Err(reason) => return Err(reason),
        };

        for name in names {
            if name == "." || name == ".." {
                continue;
            }

            // Skip known non-media sidecar files before incurring an AFC stat RPC.
            if let Some((_, ext)) = name.rsplit_once('.')
                && SKIP_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
            {
                continue;
            }

            let path = format!("{directory}/{name}");
            let info = within("cannot read the camera roll", afc.get_file_info(&path)).await?;

            if info.st_ifmt == "S_IFDIR" {
                pending.push(path);
                continue;
            }

            let Some((_, extension)) = name.rsplit_once('.') else {
                continue;
            };
            if !MEDIA.contains(&extension.to_lowercase().as_str()) {
                continue;
            }

            let file = Media {
                path,
                size: info.size as u64,
                mtime: info.modified,
                still: None,
                classification: MediaClassification::default(),
                metadata: MediaMetadata::default(),
            };

            if !file.is_video() {
                *latest = Some(file.path.clone());
            }
            media.push(file);

            if media.len().is_multiple_of(100)
                && !with(app, |state| {
                    state.roll_seen(ticket, media.len(), latest.clone())
                })
            {
                return Err("nobody is waiting for this walk".into());
            }
        }
    }

    Ok(())
}

struct PhotoRow {
    path: String,
    kind: i64,
    subtype: i64,
    playback: i64,
    depth: i64,
    adjusted: i64,
    burst: Option<String>,
    burst_kind: i64,
    burst_pick: bool,
    favorite: bool,
    hidden: bool,
    trashed: bool,
    created: Option<chrono::NaiveDateTime>,
    metadata: MediaMetadata,
}

struct PhotoDatabase {
    rows: HashMap<String, PhotoRow>,
    support: MediaSupport,
    albums: Vec<AlbumInfo>,
    album_paths: HashMap<i64, HashSet<String>>,
}

struct PhotoSource {
    remote: String,
    local: PathBuf,
    size: u64,
    modified: chrono::NaiveDateTime,
}

async fn photo_database(afc: &mut AfcClient, udid: &str) -> Option<PhotoDatabase> {
    let mut sources = Vec::new();
    for remote in [
        "/PhotoData/Photos.sqlite",
        "/PhotoData/Photos.sqlite-wal",
        "/PhotoData/Photos.sqlite-shm",
    ] {
        match within("cannot read Photos.sqlite", afc.get_file_info(remote)).await {
            Ok(info) => sources.push(PhotoSource {
                remote: remote.into(),
                local: photo_cache_dir(udid).join(name_of(remote)),
                size: info.size as u64,
                modified: info.modified,
            }),
            Err(_) if remote.ends_with("-wal") || remote.ends_with("-shm") => {}
            Err(_) => return None,
        }
    }

    for name in ["Photos.sqlite", "Photos.sqlite-wal", "Photos.sqlite-shm"] {
        let remote = format!("/PhotoData/{name}");
        if !sources.iter().any(|source| source.remote == remote) {
            let local = photo_cache_dir(udid).join(name);
            let _ = fs::remove_file(&local);
            let _ = fs::remove_file(sidecar(&local, "stamp"));
        }
    }

    for attempt in 0..2 {
        if cache_photo_files(afc, &sources, attempt > 0).await.is_err() {
            return None;
        }

        let path = sources.first().map(|source| source.local.clone())?;
        let database = tokio::task::spawn_blocking(move || parse_photo_database(&path))
            .await
            .ok()
            .and_then(Result::ok);

        if let Some(database) = database {
            return Some(database);
        }
    }

    None
}

fn photo_cache_dir(udid: &str) -> PathBuf {
    let safe = udid
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    std::env::temp_dir()
        .join("rollport")
        .join("photos")
        .join(safe)
}

async fn cache_photo_files(
    afc: &mut AfcClient,
    sources: &[PhotoSource],
    force: bool,
) -> Result<(), String> {
    let Some(first) = sources.first() else {
        return Err("Photos.sqlite is missing".into());
    };
    fs::create_dir_all(first.local.parent().unwrap_or(Path::new(".")))
        .doing("cannot create the Photos.sqlite cache")?;

    for source in sources {
        let stamp = sidecar(&source.local, "stamp");
        let expected = format!(
            "{}:{}",
            source.size,
            source.modified.and_utc().timestamp_micros()
        );
        let cached = !force
            && fs::read_to_string(&stamp).is_ok_and(|actual| actual == expected)
            && source.local.is_file();

        if cached {
            continue;
        }

        let partial = sidecar(&source.local, "part");
        let mut handle = within(
            "cannot open Photos.sqlite on the iPhone",
            afc.open(&source.remote, AfcFopenMode::RdOnly),
        )
        .await?;
        let result: Result<(), String> = async {
            let mut sink = tokio::fs::File::create(&partial)
                .await
                .doing("cannot write the Photos.sqlite cache")?;
            let mut total = 0u64;
            loop {
                let bytes = within("cannot read Photos.sqlite", handle.read_n(CHUNK)).await?;
                if bytes.is_empty() {
                    break;
                }
                total += bytes.len() as u64;
                sink.write_all(&bytes)
                    .await
                    .doing("cannot write the Photos.sqlite cache")?;
            }
            sink.flush()
                .await
                .doing("cannot write the Photos.sqlite cache")?;
            sink.sync_data()
                .await
                .doing("cannot write the Photos.sqlite cache")?;
            if total != source.size {
                return Err(format!(
                    "Photos.sqlite cache is short: {} of {} bytes",
                    total, source.size
                ));
            }
            Ok(())
        }
        .await;
        let closed =
            within_timeout(CLOSE_PATIENCE, "cannot close Photos.sqlite", handle.close()).await;
        result?;
        closed?;
        fs::rename(&partial, &source.local).doing("cannot finish the Photos.sqlite cache")?;
        fs::write(&stamp, expected).doing("cannot record the Photos.sqlite cache")?;
    }

    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("cache");
    path.with_file_name(format!("{name}.{suffix}"))
}

fn parse_photo_database(path: &Path) -> Result<PhotoDatabase, String> {
    let connection = rusqlite::Connection::open(path).doing("cannot open Photos.sqlite")?;
    let table = ["ZASSET", "ZGENERICASSET"]
        .into_iter()
        .find(|name| {
            connection
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [*name],
                    |_| Ok(()),
                )
                .is_ok()
        })
        .ok_or_else(|| "Photos.sqlite has no asset table".to_string())?;

    let columns = connection
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<std::collections::HashSet<String>, _>>()
        })
        .doing("cannot inspect Photos.sqlite")?;
    let additional_columns = sqlite_columns(&connection, "ZADDITIONALASSETATTRIBUTES");
    let extended_columns = sqlite_columns(&connection, "ZEXTENDEDATTRIBUTES");
    let additional_key = ["ZADDITIONALATTRIBUTES", "ZADDITIONALASSETATTRIBUTES"]
        .into_iter()
        .find(|name| has_column(&columns, name));
    let additional_join = additional_columns.is_ok() && additional_key.is_some();
    let extended_join = extended_columns.is_ok() && has_column(&columns, "ZEXTENDEDATTRIBUTES");
    let additional_columns = additional_columns.unwrap_or_default();
    let extended_columns = extended_columns.unwrap_or_default();
    let has = |name: &str| columns.contains(name);
    let expression = |name: &str| {
        if has(name) {
            format!("asset.\"{name}\"")
        } else {
            "NULL".into()
        }
    };
    let extended_field = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| {
                if extended_join && extended_columns.contains(*name) {
                    Some(format!("extended.\"{name}\""))
                } else if has(name) {
                    Some(format!("asset.\"{name}\""))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "NULL".into())
    };
    let additional_field = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| {
                if additional_join && additional_columns.contains(*name) {
                    Some(format!("additional.\"{name}\""))
                } else if has(name) {
                    Some(format!("asset.\"{name}\""))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "NULL".into())
    };

    let support = MediaSupport {
        database: true,
        portrait: has("ZDEPTHTYPE"),
        panorama: has("ZKINDSUBTYPE"),
        burst: has("ZAVALANCHEUUID") && has("ZAVALANCHEKIND") && has("ZVISIBILITYSTATE"),
        screenshots: has("ZKINDSUBTYPE"),
        slow_motion: has("ZKINDSUBTYPE"),
        portrait_original: has("ZADJUSTMENTSSTATE"),
        favorites: has("ZFAVORITE"),
        hidden: has("ZHIDDEN"),
    };

    let local_state = expression("ZCLOUDLOCALSTATE");
    let mut select = vec![
        expression("ZDIRECTORY"),
        expression("ZFILENAME"),
        expression("ZKIND"),
        expression("ZKINDSUBTYPE"),
        expression("ZPLAYBACKSTYLE"),
        expression("ZDEPTHTYPE"),
        expression("ZADJUSTMENTSSTATE"),
        expression("ZAVALANCHEUUID"),
        expression("ZAVALANCHEKIND"),
        expression("ZAVALANCHEPICKTYPE"),
        expression("ZVISIBILITYSTATE"),
        expression("ZTRASHEDSTATE"),
        expression("ZDATECREATED"),
        expression("ZFAVORITE"),
        expression("ZHIDDEN"),
    ];
    select.extend([
        expression("ZLATITUDE"),
        expression("ZLONGITUDE"),
        extended_field(&["ZCAMERAMAKE"]),
        extended_field(&["ZCAMERAMODEL"]),
        extended_field(&["ZLENSMODEL"]),
        extended_field(&["ZISO", "ZISORATING"]),
        extended_field(&["ZFOCALLENGTH"]),
        extended_field(&["ZAPERTURE"]),
        extended_field(&["ZEXPOSURETIME", "ZEXPOSURETIMEVALUE"]),
        extended_field(&["ZSHUTTERSPEED", "ZSHUTTERSPEEDVALUE"]),
        additional_field(&["ZTITLE"]),
        additional_field(&["ZASSETDESCRIPTION", "ZDESCRIPTION"]),
    ]);
    let joins = [
        additional_key.map(|key| {
            format!(
                "LEFT JOIN \"ZADDITIONALASSETATTRIBUTES\" additional ON additional.\"Z_PK\" = asset.\"{key}\""
            )
        }),
        extended_join.then(|| {
            "LEFT JOIN \"ZEXTENDEDATTRIBUTES\" extended ON extended.\"Z_PK\" = asset.\"ZEXTENDEDATTRIBUTES\"".to_string()
        }),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let sql = format!(
        "SELECT {} FROM \"{table}\" asset {joins} WHERE asset.\"ZDIRECTORY\" LIKE 'DCIM/%' OR ({local_state} = 1 AND (asset.\"ZDIRECTORY\" LIKE 'PhotoData/%' OR asset.\"ZDIRECTORY\" = 'CPLAssets' OR asset.\"ZDIRECTORY\" LIKE 'CPLAssets/%'))",
        select.join(", "),
    );
    let mut statement = connection
        .prepare(&sql)
        .doing("cannot query Photos.sqlite")?;
    let rows = statement
        .query_map([], |row| {
            let directory: String = row.get(0)?;
            let filename: String = row.get(1)?;
            let directory = if directory == "CPLAssets" || directory.starts_with("CPLAssets/") {
                format!("PhotoData/{directory}")
            } else {
                directory
            };
            let path = format!("/{}/{filename}", directory.trim_end_matches('/'));
            let pick_type = row.get::<_, Option<i64>>(9)?.unwrap_or_default();
            let visibility = row.get::<_, Option<i64>>(10)?;
            Ok(PhotoRow {
                path,
                kind: row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                subtype: row.get::<_, Option<i64>>(3)?.unwrap_or_default(),
                playback: row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                depth: row.get::<_, Option<i64>>(5)?.unwrap_or_default(),
                adjusted: row.get::<_, Option<i64>>(6)?.unwrap_or_default(),
                burst: row.get(7)?,
                burst_kind: row.get::<_, Option<i64>>(8)?.unwrap_or_default(),
                burst_pick: visibility == Some(0) || (visibility.is_none() && pick_type & 16 != 0),
                trashed: row.get::<_, Option<i64>>(11)?.unwrap_or_default() == 1,
                created: row.get::<_, Option<f64>>(12)?.and_then(apple_date),
                favorite: row.get::<_, Option<i64>>(13)?.unwrap_or_default() == 1,
                hidden: row.get::<_, Option<i64>>(14)?.unwrap_or_default() == 1,
                metadata: MediaMetadata {
                    latitude: coordinate(row.get(15)?, -90.0, 90.0),
                    longitude: coordinate(row.get(16)?, -180.0, 180.0),
                    camera_make: text(row.get(17)?),
                    camera_model: text(row.get(18)?),
                    lens_model: text(row.get(19)?),
                    iso: row.get(20)?,
                    focal_length: row.get(21)?,
                    aperture: row.get(22)?,
                    exposure_time: row.get(23)?,
                    shutter_speed: row.get(24)?,
                    title: text(row.get(25)?),
                    description: text(row.get(26)?),
                },
            })
        })
        .doing("cannot read Photos.sqlite")?
        .collect::<Result<Vec<_>, _>>()
        .doing("cannot read Photos.sqlite")?;

    let rows_map: HashMap<String, PhotoRow> = rows
        .into_iter()
        .map(|row| (row.path.to_lowercase(), row))
        .collect();
    let (albums, album_paths) = parse_albums(&connection, table);

    Ok(PhotoDatabase {
        rows: rows_map,
        support,
        albums,
        album_paths,
    })
}

fn parse_albums(
    connection: &rusqlite::Connection,
    asset_table: &str,
) -> (Vec<AlbumInfo>, HashMap<i64, HashSet<String>>) {
    let Ok(album_cols) = sqlite_columns(connection, "ZGENERICALBUM") else {
        return (Vec::new(), HashMap::new());
    };
    if !album_cols.contains("Z_PK") || !album_cols.contains("ZTITLE") {
        return (Vec::new(), HashMap::new());
    }

    // Core Data names the many-to-many join table Z_<N>ASSETS (e.g. Z_28ASSETS).
    let join_info: Option<(String, String, String)> = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'Z_%ASSETS'")
        .ok()
        .and_then(|mut stmt| {
            let names: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .ok()?
                .flatten()
                .collect();
            for name in names {
                let Ok(cols) = sqlite_columns(connection, &name) else {
                    continue;
                };
                let album_col = cols.iter().find(|c| c.ends_with("ALBUMS")).cloned();
                let asset_col = cols.iter().find(|c| c.ends_with("ASSETS")).cloned();
                if let (Some(ac), Some(sc)) = (album_col, asset_col) {
                    return Some((name, ac, sc));
                }
            }
            None
        });

    let Some((join_table, album_col, asset_col)) = join_info else {
        return (Vec::new(), HashMap::new());
    };

    let kind_filter = if album_cols.contains("ZKIND") {
        "AND a.\"ZKIND\" = 2"
    } else {
        ""
    };
    let trashed_filter = if album_cols.contains("ZTRASHEDSTATE") {
        "AND COALESCE(a.\"ZTRASHEDSTATE\", 0) = 0"
    } else {
        ""
    };

    let sql = format!(
        "SELECT a.\"Z_PK\", a.\"ZTITLE\", asset.\"ZDIRECTORY\", asset.\"ZFILENAME\" \
         FROM \"ZGENERICALBUM\" a \
         JOIN \"{join_table}\" j ON j.\"{album_col}\" = a.\"Z_PK\" \
         JOIN \"{asset_table}\" asset ON asset.\"Z_PK\" = j.\"{asset_col}\" \
         WHERE a.\"ZTITLE\" IS NOT NULL AND trim(a.\"ZTITLE\") != '' {kind_filter} {trashed_filter}"
    );

    let Ok(mut stmt) = connection.prepare(&sql) else {
        return (Vec::new(), HashMap::new());
    };

    let mut titles: HashMap<i64, String> = HashMap::new();
    let mut album_paths: HashMap<i64, HashSet<String>> = HashMap::new();

    let Ok(iter) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    }) else {
        return (Vec::new(), HashMap::new());
    };

    for entry in iter.flatten() {
        let (id, title, dir, filename) = entry;
        let title = title.trim().to_string();
        if title.is_empty() {
            continue;
        }
        let dir = if dir == "CPLAssets" || dir.starts_with("CPLAssets/") {
            format!("PhotoData/{dir}")
        } else {
            dir
        };
        let path = format!("/{}/{filename}", dir.trim_end_matches('/')).to_lowercase();
        titles.entry(id).or_insert(title);
        album_paths.entry(id).or_default().insert(path);
    }

    let albums = titles
        .into_iter()
        .map(|(id, name)| AlbumInfo {
            id,
            name,
            count: album_paths.get(&id).map_or(0, HashSet::len),
        })
        .collect();

    (albums, album_paths)
}

fn sqlite_columns(
    connection: &rusqlite::Connection,
    table: &str,
) -> Result<std::collections::HashSet<String>, String> {
    connection
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<std::collections::HashSet<String>, _>>()
        })
        .doing("cannot inspect Photos.sqlite")
}

fn has_column(columns: &std::collections::HashSet<String>, name: &str) -> bool {
    columns.contains(name)
}

fn text(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    })
}

fn coordinate(value: Option<f64>, minimum: f64, maximum: f64) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value >= minimum && *value <= maximum)
}

fn apple_date(seconds: f64) -> Option<chrono::NaiveDateTime> {
    chrono::DateTime::from_timestamp(978_307_200 + seconds as i64, 0).map(|date| date.naive_utc())
}

fn classify_media(media: &mut [Media], rows: &HashMap<String, PhotoRow>, support: MediaSupport) {
    for file in media {
        file.classification.support = support;
        let Some(row) = rows.get(&file.path.to_lowercase()) else {
            continue;
        };

        if let Some(created) = row.created {
            file.mtime = created;
        }
        file.metadata = row.metadata.clone();
        file.classification.known = true;
        file.classification.live = row.subtype == 2 || row.playback == 3;
        file.classification.portrait = row.kind == 0 && row.depth == 1;
        file.classification.portrait_original = false;
        file.classification.panorama = row.kind == 0 && row.subtype == 1;
        file.classification.burst = (row.kind == 0 && row.burst_kind == 1)
            .then_some(row.burst.as_ref().map(|_| row.burst_pick))
            .flatten();
        file.classification.screenshot = row.kind == 0 && row.subtype == 10;
        file.classification.slow_motion = row.kind == 1 && row.subtype == 101;
        file.classification.favorite = row.favorite;
        file.classification.hidden = row.hidden;
        file.classification.edited = row.adjusted != 0;
        file.classification.trashed = row.trashed;
    }
}

async fn add_portrait_renders(
    afc: &mut AfcClient,
    media: &mut Vec<Media>,
    rows: &HashMap<String, PhotoRow>,
) -> Result<(), String> {
    const ROOT: &str = "/PhotoData/Mutations/DCIM";
    let mut pending = vec![ROOT.to_string()];
    let mut renders = Vec::new();
    let mut portrait_originals = HashSet::new();
    // Include all adjusted photo assets (portraits and regular edits).
    let adjusted_photos: HashMap<String, &PhotoRow> = rows
        .values()
        .filter(|row| row.kind == 0 && row.adjusted != 0)
        .map(|row| (stem(&row.path).to_lowercase(), row))
        .collect();

    if adjusted_photos.is_empty() {
        return Ok(());
    }

    while let Some(directory) = pending.pop() {
        let names = match within("cannot read PhotoData/Mutations", afc.list_dir(&directory)).await
        {
            Ok(names) => names,
            Err(_) if directory == ROOT => return Ok(()),
            Err(reason) => return Err(reason),
        };
        for name in names {
            if name == "." || name == ".." {
                continue;
            }
            if let Some((_, ext)) = name.rsplit_once('.')
                && SKIP_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
            {
                continue;
            }
            let path = format!("{directory}/{name}");
            let info = within("cannot read PhotoData/Mutations", afc.get_file_info(&path)).await?;
            if info.st_ifmt == "S_IFDIR" {
                pending.push(path);
                continue;
            }
            if !name.eq_ignore_ascii_case("FullSizeRender.heic")
                && !name.eq_ignore_ascii_case("FullSizeRender.jpg")
            {
                continue;
            }

            let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
            let Some(adjustments) = parts.iter().position(|part| *part == "Adjustments") else {
                continue;
            };
            let original_stem = format!("/{}", parts[..adjustments].join("/")).to_lowercase();
            let Some(row) = adjusted_photos.get(&original_stem) else {
                continue;
            };

            let is_portrait = row.depth == 1;
            if is_portrait {
                portrait_originals.insert(original_stem);
            }
            let mut classification = MediaClassification::default();
            classification.known = true;
            classification.support = media
                .first()
                .map(|file| file.classification.support)
                .unwrap_or_default();
            classification.portrait = is_portrait;
            classification.portrait_render = is_portrait;
            classification.edited = true;
            renders.push(Media {
                path,
                size: info.size as u64,
                mtime: row.created.unwrap_or(info.modified),
                still: None,
                classification,
                metadata: row.metadata.clone(),
            });
        }
    }

    for file in media.iter_mut() {
        if portrait_originals.contains(&stem(&file.path).to_lowercase()) {
            file.classification.portrait_original = true;
        }
    }
    media.extend(renders);
    Ok(())
}

/// A .mov beside an image of the same name is the video half of a Live Photo,
/// and carries the image's time.
pub fn mark_live_videos(media: &mut [Media]) {
    let images: HashMap<String, (chrono::NaiveDateTime, MediaMetadata)> = media
        .iter()
        .filter(|file| {
            matches!(
                extension(&file.path).as_deref(),
                Some("heic" | "heif" | "jpg" | "jpeg" | "dng")
            )
        })
        .map(|file| (stem(&file.path), (file.mtime, file.metadata.clone())))
        .collect();

    for file in media.iter_mut() {
        if let Some(still) = match extension(&file.path).as_deref() {
            Some("mov") => images.get(&stem(&file.path)).cloned(),
            _ => None,
        } {
            file.still = Some(still.0);
            fill_metadata(&mut file.metadata, &still.1);
            file.classification.live_video = true;
        }
    }

    let live_stems: std::collections::HashSet<String> = media
        .iter()
        .filter(|file| file.is_live_video())
        .map(|file| stem(&file.path))
        .collect();

    for file in media.iter_mut() {
        if !file.is_video() && live_stems.contains(&stem(&file.path)) {
            file.classification.live = true;
        }
    }
}

fn fill_metadata(target: &mut MediaMetadata, source: &MediaMetadata) {
    target.latitude = target.latitude.or(source.latitude);
    target.longitude = target.longitude.or(source.longitude);
    target.camera_make = target
        .camera_make
        .clone()
        .or_else(|| source.camera_make.clone());
    target.camera_model = target
        .camera_model
        .clone()
        .or_else(|| source.camera_model.clone());
    target.lens_model = target
        .lens_model
        .clone()
        .or_else(|| source.lens_model.clone());
    target.iso = target.iso.or(source.iso);
    target.focal_length = target.focal_length.or(source.focal_length);
    target.aperture = target.aperture.or(source.aperture);
    target.exposure_time = target.exposure_time.or(source.exposure_time);
    target.shutter_speed = target.shutter_speed.or(source.shutter_speed);
    target.title = target.title.clone().or_else(|| source.title.clone());
    target.description = target
        .description
        .clone()
        .or_else(|| source.description.clone());
}

pub fn extension(path: &str) -> Option<String> {
    path.rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase())
}

/// The whole path without its extension, so pairing is per folder.
pub fn stem(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(stem, _)| stem.to_lowercase())
        .unwrap_or_else(|| path.to_lowercase())
}

pub const CHUNK: usize = 1 << 20;

/// How often the window hears about progress.
const ANNOUNCE: Duration = Duration::from_millis(200);

/// How long it takes a change in speed to be most of what the rate says. A
/// long import should not be judged by how its first file went, and a phone
/// that slows down halfway should be believed within a few seconds.
const SETTLE: f64 = 8.0;

/// No time left is quoted before the rate has this many seconds behind it.
const WARM_UP: f64 = 3.0;
/// Below this rate an ETA is too unstable to show, especially while AFC is
/// retrying a connection or handling many small files.
const MIN_ETA_RATE: f64 = 1024.0;

/// A quoted time left counts down with the clock, and is replaced only when it
/// has stood this long and the fresh estimate is this far from it. Quoted
/// again on every announcement, it changed several times a second.
const REQUOTE: f64 = 5.0;
const DRIFT: f64 = 0.1;

/// The time left to show, as (seconds left, quoted at), in seconds since the
/// run began: the standing quote, or a new one from `fresh` when there is
/// none yet or the standing one has drifted.
fn requote(quote: Option<(f64, f64)>, fresh: Option<f64>, now: f64) -> Option<(f64, f64)> {
    let fresh = fresh.filter(|_| now >= WARM_UP)?;

    match quote {
        Some((left, at)) => {
            let shown = (left - (now - at)).max(0.0);
            let drifted = (fresh - shown).abs() > DRIFT * shown.max(1.0);

            if now - at >= REQUOTE && drifted {
                Some((fresh, now))
            } else {
                quote
            }
        }
        None => Some((fresh, now)),
    }
}

/// The file's own name, without the folders it sat in.
pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Four connections at once. When the files are small most of the time goes
/// on waiting for the phone to answer rather than on reading, so four fetches
/// overlap — the number the CLI has always asked of real hardware.
const WORKERS: usize = 4;

/// A file that fails gets two more goes, a moment apart. A wobble on one file
/// is not a reason to leave it for the next run, and a long run should not
/// stall on one that will never arrive.
const ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(250);
const METADATA_PROGRESS_BATCH: usize = 100;
/// Records are committed this many at a time, or this often, whichever first.
const RECORD_BATCH: usize = 100;
const RECORD_EVERY: Duration = Duration::from_secs(3);
const ROOM_CACHE_TTL: Duration = Duration::from_secs(2);

fn retry_backoff(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_millis(250),
        1 => Duration::from_millis(750),
        _ => Duration::from_millis(1500),
    }
}

struct RoomCache {
    available: u64,
    checked_at: Instant,
}

impl RoomCache {
    fn new(destination: &Path) -> Self {
        Self {
            available: room(destination),
            checked_at: Instant::now(),
        }
    }

    fn get(&mut self, destination: &Path, force: bool) -> u64 {
        if force || self.checked_at.elapsed() >= ROOM_CACHE_TTL {
            self.available = room(destination);
            self.checked_at = Instant::now();
        }
        self.available
    }

    fn consumed(&mut self, bytes: u64) {
        self.available = self.available.saturating_sub(bytes);
    }
}

type DirCandidates = HashMap<(String, Option<String>), Vec<PathBuf>>;

#[derive(Default)]
struct DirIndex {
    dirs: HashMap<PathBuf, DirCandidates>,
}

impl DirIndex {
    fn candidates(&mut self, parent: &Path, stem: &str, extension: Option<&str>) -> Vec<PathBuf> {
        let entry = self.dirs.entry(parent.to_path_buf()).or_insert_with(|| {
            let mut map = DirCandidates::new();
            let Ok(entries) = fs::read_dir(parent) else {
                return map;
            };
            for item in entries.flatten() {
                let file_name = item.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                let (raw_stem, raw_ext) = match name.rsplit_once('.') {
                    Some((s, e)) if !s.is_empty() => (s, Some(e)),
                    _ => (name, None),
                };
                let path = item.path();
                let ext = raw_ext.map(str::to_lowercase);
                let exact = raw_stem.to_lowercase();
                map.entry((exact, ext.clone()))
                    .or_default()
                    .push(path.clone());
                if let Some((base, suffix)) = raw_stem.rsplit_once('_')
                    && !suffix.is_empty()
                    && suffix.chars().all(|c| c.is_ascii_digit())
                {
                    map.entry((base.to_lowercase(), ext))
                        .or_default()
                        .push(path);
                }
            }
            map
        });

        let key = (stem.to_lowercase(), extension.map(str::to_lowercase));
        entry.get(&key).cloned().unwrap_or_default()
    }
}

/// ExifTool processes run side by side, one per worker. They rewrite files in
/// the local staging folder, never on the destination: on a network drive
/// that rewrite was the whole file read back and sent again.
const EXIFTOOLS: usize = WORKERS;

/// Where a copy's time goes, summed over the workers, in microseconds.
/// Appended to rollport-timing.log in the temp folder every TIMING_EVERY
/// files and when the run ends.
#[derive(Default)]
struct Timing {
    fetched: AtomicU64,
    check: AtomicU64,
    room: AtomicU64,
    open: AtomicU64,
    read: AtomicU64,
    write: AtomicU64,
    close: AtomicU64,
    exif_wait: AtomicU64,
    exif: AtomicU64,
    stage: AtomicU64,
    publish: AtomicU64,
    record: AtomicU64,
}

const TIMING_EVERY: usize = 200;

impl Timing {
    /// Adds the time since `since` to `slot`, and returns now for the next.
    fn add(slot: &AtomicU64, since: Instant) -> Instant {
        let now = Instant::now();
        slot.fetch_add((now - since).as_micros() as u64, Ordering::Relaxed);
        now
    }

    fn log(&self, destination: &Path, done: usize, streamed: u64, elapsed: Duration) {
        let ms = |slot: &AtomicU64, over: u64| {
            slot.load(Ordering::Relaxed) as f64 / 1000.0 / over.max(1) as f64
        };
        let fetched = self.fetched.load(Ordering::Relaxed);
        let all = done as u64;
        let seconds = elapsed.as_secs_f64().max(0.001);
        let line = format!(
            "[{}] {} | done={done} fetched={fetched} wall={seconds:.1}s {:.1}MB/s {:.0}ms/file \
             | per file (ms, summed over {WORKERS} workers): check={:.0} record={:.0} \
             | per fetched file: room={:.0} open={:.0} read={:.0} write={:.0} close={:.0} \
             exif_wait={:.0} exif={:.0} stage={:.0} publish={:.0}\n",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default(),
            destination.display(),
            streamed as f64 / 1e6 / seconds,
            seconds * 1000.0 / all.max(1) as f64,
            ms(&self.check, all),
            ms(&self.record, all),
            ms(&self.room, fetched),
            ms(&self.open, fetched),
            ms(&self.read, fetched),
            ms(&self.write, fetched),
            ms(&self.close, fetched),
            ms(&self.exif_wait, fetched),
            ms(&self.exif, fetched),
            ms(&self.stage, fetched),
            ms(&self.publish, fetched),
        );
        let _ = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("rollport-timing.log"))
            .and_then(|mut log| log.write_all(line.as_bytes()));
    }
}

#[derive(Clone)]
struct MetadataWriter {
    tools: Arc<Vec<Mutex<ExifTool>>>,
    next: Arc<AtomicUsize>,
}

struct ExifTool {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Drop for ExifTool {
    fn drop(&mut self) {
        let _ = self._child.kill();
        let _ = self._child.wait();
    }
}

impl MetadataWriter {
    fn new(
        app: &AppHandle,
        settings: MetadataSettings,
        media: &[Media],
    ) -> Result<Option<Self>, String> {
        let needed = media
            .iter()
            .filter(|file| metadata_needed(file, settings))
            .count();
        if needed == 0 {
            return Ok(None);
        }

        let tool = exiftool_path(app).ok_or_else(|| {
            "metadata processing is enabled, but the bundled ExifTool is missing".to_string()
        })?;
        let count = needed.min(EXIFTOOLS);
        let tools = (0..count)
            .map(|_| ExifTool::start(&tool).map(Mutex::new))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some(Self {
            tools: Arc::new(tools),
            next: Arc::new(AtomicUsize::new(0)),
        }))
    }

    async fn apply(
        &self,
        path: &Path,
        metadata: &MediaMetadata,
        settings: MetadataSettings,
        timing: Arc<Timing>,
    ) -> Result<(), String> {
        let path = path.to_path_buf();
        let metadata = metadata.clone();
        let (tools, next) = (self.tools.clone(), self.next.clone());
        tokio::task::spawn_blocking(move || {
            let waited = Instant::now();
            // A free process first; if all are busy, wait on the next in turn.
            let mut tool = tools
                .iter()
                .find_map(|tool| tool.try_lock().ok())
                .unwrap_or_else(|| {
                    tools[next.fetch_add(1, Ordering::Relaxed) % tools.len()]
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                });
            let started = Timing::add(&timing.exif_wait, waited);
            let applied = tool.apply(&path, &metadata, settings);
            Timing::add(&timing.exif, started);
            applied
        })
        .await
        .doing("ExifTool stopped unexpectedly")?
    }
}

impl ExifTool {
    fn start(tool: &Path) -> Result<Self, String> {
        let mut child = Command::new(tool)
            .args(["-stay_open", "True", "-@", "-", "-charset", "filename=utf8"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .doing("cannot start ExifTool")?;
        let input = match child.stdin.take() {
            Some(input) => input,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("cannot open ExifTool input".into());
            }
        };
        let output = match child.stdout.take() {
            Some(output) => output,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("cannot open ExifTool output".into());
            }
        };

        Ok(Self {
            _child: child,
            input,
            output: BufReader::new(output),
        })
    }

    fn apply(
        &mut self,
        path: &Path,
        metadata: &MediaMetadata,
        settings: MetadataSettings,
    ) -> Result<(), String> {
        let mut args = vec!["-overwrite_original".to_string(), "-P".to_string()];
        let mut writes = false;

        if settings.location == MetadataMode::FillMissing
            && let (Some(latitude), Some(longitude)) = (metadata.latitude, metadata.longitude)
        {
            args.push("-wm=c".into());
            args.push(format!("-GPSLatitude={latitude}"));
            args.push(format!("-GPSLongitude={longitude}"));
            writes = true;
        }

        if settings.camera == MetadataMode::FillMissing {
            let before = args.len();
            args.push("-wm=c".into());
            writes |= push_text(&mut args, "Make", metadata.camera_make.as_deref());
            writes |= push_text(&mut args, "Model", metadata.camera_model.as_deref());
            writes |= push_text(&mut args, "LensModel", metadata.lens_model.as_deref());
            writes |= push_number(&mut args, "ISO", metadata.iso);
            writes |= push_number(&mut args, "FocalLength", metadata.focal_length);
            writes |= push_number(&mut args, "FNumber", metadata.aperture);
            writes |= push_number(&mut args, "ExposureTime", metadata.exposure_time);
            writes |= push_number(&mut args, "ShutterSpeedValue", metadata.shutter_speed);
            if args.len() == before + 1 {
                args.pop();
            }
        }

        if settings.title == MetadataMode::FillMissing {
            let before = args.len();
            args.push("-wm=c".into());
            writes |= push_text(&mut args, "Title", metadata.title.as_deref());
            writes |= push_text(&mut args, "Description", metadata.description.as_deref());
            if args.len() == before + 1 {
                args.pop();
            }
        }

        if !writes {
            return Ok(());
        }

        args.push(path.to_string_lossy().into_owned());
        for argument in args {
            writeln!(self.input, "{argument}").doing("cannot send metadata to ExifTool")?;
        }
        writeln!(self.input, "-execute").doing("cannot send metadata command to ExifTool")?;
        self.input.flush().doing("cannot flush metadata command")?;

        let mut output = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            if self
                .output
                .read_line(&mut line)
                .doing("cannot read ExifTool output")?
                == 0
            {
                return Err("ExifTool closed before reporting the result".into());
            }
            if line.trim_end() == "{ready}" {
                break;
            }
            output.push_str(&line);
        }

        if output
            .lines()
            .any(|line| line.starts_with("Error:") || line.starts_with("Warning:"))
        {
            return Err(output.trim().to_string());
        }

        Ok(())
    }
}

fn exiftool_path(app: &AppHandle) -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = std::env::var_os("ROLLPORT_EXIFTOOL") {
        paths.push(PathBuf::from(path));
    }
    if let Ok(resource) = app.path().resource_dir() {
        paths.push(resource.join("exiftool").join("exiftool.exe"));
    }
    paths.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("exiftool")
            .join("exiftool.exe"),
    );
    paths.into_iter().find(|path| path.is_file())
}

fn metadata_needed(file: &Media, settings: MetadataSettings) -> bool {
    (settings.location == MetadataMode::FillMissing
        && file.metadata.latitude.is_some()
        && file.metadata.longitude.is_some())
        || (settings.camera == MetadataMode::FillMissing
            && (file.metadata.camera_make.is_some()
                || file.metadata.camera_model.is_some()
                || file.metadata.lens_model.is_some()
                || file.metadata.iso.is_some()
                || file.metadata.focal_length.is_some()
                || file.metadata.aperture.is_some()
                || file.metadata.exposure_time.is_some()
                || file.metadata.shutter_speed.is_some()))
        || (settings.title == MetadataMode::FillMissing
            && (file.metadata.title.is_some() || file.metadata.description.is_some()))
}

fn push_text(args: &mut Vec<String>, tag: &str, value: Option<&str>) -> bool {
    if let Some(value) = value {
        args.push(format!("-{tag}={value}"));
        true
    } else {
        false
    }
}

fn push_number<T: std::fmt::Display>(args: &mut Vec<String>, tag: &str, value: Option<T>) -> bool {
    if let Some(value) = value {
        args.push(format!("-{tag}={value}"));
        true
    } else {
        false
    }
}

pub struct CopyFiles {
    pub media: Vec<Media>,
    pub metadata: Vec<Media>,
}

pub async fn copy_all(
    app: &AppHandle,
    udid: &str,
    destination: &Path,
    files: CopyFiles,
    album_names: HashMap<String, String>,
    settings: Settings,
    cancel: &Arc<AtomicBool>,
) -> Result<Report, String> {
    // That the phone will talk to us at all, established once, before four
    // workers each decide it for themselves, and before rollport-library.db is made: a
    // first run that cannot reach the phone writes nothing into the folder.
    let mut first = Some(files_of(udid).await?);
    let CopyFiles { media, metadata } = files;

    // Opening rollport-library.db is blocking work, kept off the async workers.
    let metadata_settings = settings.metadata;
    let export_format = settings.export_format;
    let metadata_count = metadata.len();
    let opened = tokio::task::spawn_blocking({
        let destination = destination.to_path_buf();

        move || {
            // Before anything is written: another import into this folder, from
            // another window, user or computer, would fetch the same photos.
            let lock = lock_folder(&destination)?;

            // The one moment a rollport-library.db is brought into being, if it is not
            // there yet. Until now the folder was somewhere you had chosen,
            // not something we had written to. Files are named with the layout
            // it then holds: one that has imported keeps its own.
            let library = Library::create(&destination)?;
            library.write_settings(&settings)?;

            let layout = library
                .setting("layout")?
                .unwrap_or_else(crate::state::default_layout);

            sweep(&destination);
            // And what a killed run left in the staging folder.
            sweep(&std::env::temp_dir().join("rollport"));

            Ok::<_, String>((library, layout, lock))
        }
    })
    .await
    .doing("cannot read rollport-library.db")?;

    // Held until the copy returns, and let go by the system if the app dies.
    let (library, layout, _lock) = opened?;
    let library = Arc::new(Mutex::new(library));
    let album_names = Arc::new(album_names);
    let is_network = on_network(destination);
    let convert_heic = export_format != ExportFormat::Original;
    let mut all_media = metadata;
    all_media.extend(media);
    let fetch = Arc::new(all_media);
    let metadata = MetadataWriter::new(app, metadata_settings, &fetch)?.map(Arc::new);
    let staging = std::env::temp_dir().join("rollport");
    if is_network || metadata.is_some() || convert_heic {
        let _ = fs::create_dir_all(&staging);
    }

    let total = fetch.len();
    let total_bytes = fetch.iter().map(|file| file.size).sum::<u64>();
    let started = Instant::now();
    let mut announce_tick = tokio::time::interval(ANNOUNCE);
    announce_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    // A rate that discounts the past, and the sample it is measured against.
    // Measured on bytes as they stream, not as files finish: four workers
    // finishing a big video in one sample read as a burst of speed.
    let streamed = Arc::new(AtomicU64::new(0));
    // What the files being copied right now have still to write: the disk
    // does not yet show it.
    let held = Arc::new(Mutex::new(0u64));
    let room_cache = Arc::new(Mutex::new(RoomCache::new(destination)));
    let dir_index = Arc::new(Mutex::new(DirIndex::default()));
    let mut rate = 0f64;
    let mut sampled = Instant::now();
    let mut sampled_bytes = 0u64;
    let mut quote = None;

    let mut done = 0;
    let mut imported = 0;
    let mut updated = 0;
    let mut lost = Lost::default();
    let mut bytes = 0;
    let mut copied_bytes = 0;
    let mut latest = None;
    let mut landed = Vec::new();

    // Why the run is over before its end, once the folder has said. The
    // workers are stopped by the flag, between chunks, and drained: aborting
    // one mid-read drops an AFC file unclosed, which idevice asserts against.
    let mut fatal = None;
    let mut full = false;
    let mut metadata_done = Vec::new();
    // Files waiting to be recorded, committed together. One left unrecorded
    // by a crash is on disk, and the next run records it as already there.
    let mut pending: Vec<Media> = Vec::new();
    let mut flushed = Instant::now();

    let timing = Arc::new(Timing::default());
    // Folders this run has made or found, asked of the disk once each.
    let made = Arc::new(Mutex::new(HashSet::<PathBuf>::new()));
    let cursor = Arc::new(AtomicUsize::new(0));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut pool = tokio::task::JoinSet::new();

    for _ in 0..WORKERS {
        // The first worker inherits the connection that has already proved
        // itself. The rest open their own, and one that cannot open one leaves
        // its share of the queue to the others.
        let mut afc = first.take();

        let (fetch, cursor, tx, cancel, streamed, held, metadata) = (
            fetch.clone(),
            cursor.clone(),
            tx.clone(),
            cancel.clone(),
            streamed.clone(),
            held.clone(),
            metadata.clone(),
        );
        let (timing, made, room_cache, dir_index, staging, album_names) = (
            timing.clone(),
            made.clone(),
            room_cache.clone(),
            dir_index.clone(),
            staging.clone(),
            album_names.clone(),
        );
        let (udid, destination, layout) =
            (udid.to_string(), destination.to_path_buf(), layout.clone());

        pool.spawn(async move {
            while !cancel.load(Ordering::Relaxed) {
                let index = cursor.fetch_add(1, Ordering::Relaxed);

                let Some(file) = fetch.get(index) else { break };

                // Only ever sent when the loop below breaks before its first
                // attempt, which is the one case: somebody pressed Stop.
                let mut outcome = Err(Failed::File("stopped".to_string()));

                for attempt in 0..ATTEMPTS {
                    // Stop is not a failure to retry. Without this the worker
                    // spends two more AFC handshakes and a second of backoff
                    // rediscovering that it was told to stop.
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }

                    let client = match &mut afc {
                        Some(client) => client,
                        None => match files_of(&udid).await {
                            Ok(open) => afc.insert(open),
                            Err(reason) => {
                                outcome = Err(Failed::File(reason));
                                if attempt + 1 < ATTEMPTS {
                                    tokio::time::sleep(retry_backoff(attempt)).await;
                                }
                                continue;
                            }
                        },
                    };

                    outcome = copy(
                        client,
                        file,
                        &destination,
                        &layout,
                        album_names
                            .get(&file.path.to_lowercase())
                            .map(String::as_str),
                        is_network,
                        export_format,
                        &staging,
                        &cancel,
                        &streamed,
                        &held,
                        &room_cache,
                        &dir_index,
                        metadata.as_deref(),
                        metadata_settings,
                        index < metadata_count,
                        &timing,
                        &made,
                    )
                    .await;

                    if !worth_again(&outcome) {
                        break;
                    }

                    // Drop the AFC connection only when the failure looks transport-related.
                    // Keeping a healthy connection avoids reconnect storms across workers.
                    if matches!(&outcome, Err(Failed::File(reason)) if is_connection_error(reason))
                    {
                        afc = None;
                    }

                    if attempt + 1 < ATTEMPTS {
                        tokio::time::sleep(retry_backoff(attempt)).await;
                    }
                }

                if tx.send((index, outcome)).is_err() {
                    break;
                }
            }
        });
    }

    // Every worker holds a clone; this one would keep the loop below waiting
    // for a sender that never sends.
    drop(tx);

    let emit_progress = |app: &AppHandle,
                         started: Instant,
                         streamed: &AtomicU64,
                         sampled: &mut Instant,
                         sampled_bytes: &mut u64,
                         rate: &mut f64,
                         quote: &mut Option<(f64, f64)>,
                         done: usize,
                         total: usize,
                         bytes: u64,
                         total_bytes: u64,
                         latest: &Option<String>| {
        let over = sampled.elapsed().as_secs_f64();
        let arrived = streamed.load(Ordering::Relaxed);

        if over > 0.0 {
            let just_now = arrived.saturating_sub(*sampled_bytes) as f64 / over;
            let weight = 1.0 - (-over / SETTLE).exp();

            *rate = if *rate == 0.0 {
                just_now
            } else {
                *rate + (just_now - *rate) * weight
            };

            *sampled = Instant::now();
            *sampled_bytes = arrived;
        }

        let fresh = (*rate > MIN_ETA_RATE)
            .then(|| total_bytes.saturating_sub(arrived) as f64 / *rate)
            .filter(|eta| eta.is_finite());
        let now = started.elapsed().as_secs_f64();
        *quote = requote(*quote, fresh, now);

        let shown_bytes = bytes.max(arrived).min(total_bytes);
        with(app, |state| {
            state.progress(Progress {
                done,
                total,
                bytes: shown_bytes,
                total_bytes,
                eta: quote.map(|(left, at)| (left - (now - at)).max(0.0) as u64),
                latest: latest.clone(),
            })
        });
    };

    loop {
        tokio::select! {
            _ = announce_tick.tick() => {
                // Keep progress and ETA moving even while workers stream large videos.
                emit_progress(
                    app,
                    started,
                    &streamed,
                    &mut sampled,
                    &mut sampled_bytes,
                    &mut rate,
                    &mut quote,
                    done,
                    total,
                    bytes,
                    total_bytes,
                    &latest,
                );
            }
            received = rx.recv() => {
                let Some((index, outcome)) = received else {
                    break;
                };

                let file = &fetch[index];
                // A fresh copy had its metadata written too; without marking it, the
                // next run offers every file it just imported again.
                let metadata_candidate = match &outcome {
                    Ok(Copied::Fetched) => index < metadata_count || metadata.is_some(),
                    Ok(Copied::Already) => index < metadata_count,
                    _ => false,
                };

                done += 1;
                bytes += file.size;

                let recording = Instant::now();
                let recorded = match outcome {
                    Ok(Copied::Fetched) => {
                        if index < metadata_count {
                            updated += 1;
                        }
                        imported += 1;
                        landed.push(file);
                        copied_bytes += file.size;

                        // A Live Photo's clip has no thumbnail; its still stands for it.
                        if !file.is_live_video() {
                            latest = Some(file.path.clone());
                        }

                        pending.push(file.clone());
                        Ok(())
                    }
                    // It was already on disk but the folder had never been told.
                    // Recording it is what stops it being offered as new for ever.
                    Ok(Copied::Already) => {
                        if index < metadata_count {
                            updated += 1;
                        }
                        pending.push(file.clone());
                        Ok(())
                    }
                    // A folder that cannot be written to is the end of the run: every
                    // file left would fail the same way, three times each, with a
                    // timeout between.
                    Err(Failed::Folder(reason)) => Err(reason),
                    // What fits is copied; the rest waits for space. Not a failure, and
                    // not the end: the files in flight finish, and a smaller one later
                    // in the list may still fit. Said once, at the end.
                    Err(Failed::Full) => {
                        full = true;
                        Ok(())
                    }
                    // A file we cannot read is one file, not the end of the run. The
                    // rest of the camera roll is still worth copying, and the folder
                    // will offer this one again next time.
                    Err(Failed::File(reason)) => {
                        lost.add(name_of(&file.path), reason, cancel.load(Ordering::Relaxed));
                        Ok(())
                    }
                };
                let recorded = if let Err(reason) = recorded {
                    Err(reason)
                } else if !pending.is_empty()
                    && (pending.len() >= RECORD_BATCH || flushed.elapsed() >= RECORD_EVERY)
                {
                    flushed = Instant::now();
                    let batch = std::mem::take(&mut pending);
                    let lib = library.clone();
                    tokio::task::spawn_blocking(move || {
                        let refs: Vec<&Media> = batch.iter().collect();
                        lib.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .record_all(&refs)
                    })
                    .await
                    .doing("cannot record the import")?
                } else {
                    Ok(())
                };
                Timing::add(&timing.record, recording);

                if done % TIMING_EVERY == 0 {
                    timing.log(
                        destination,
                        done,
                        streamed.load(Ordering::Relaxed),
                        started.elapsed(),
                    );
                }

                if let Err(reason) = recorded {
                    cancel.store(true, Ordering::Relaxed);
                    fatal.get_or_insert(reason);
                } else if metadata_candidate {
                    metadata_done.push(key(file));
                    if metadata_done.len() >= METADATA_PROGRESS_BATCH {
                        let batch = std::mem::take(&mut metadata_done);
                        let lib = library.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            lib.lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .mark_metadata_migrated(&batch)
                        })
                        .await
                        .doing("cannot record metadata progress")?;
                        if let Err(reason) = res {
                            cancel.store(true, Ordering::Relaxed);
                            fatal.get_or_insert(reason);
                        }
                    }
                }

                if done == total {
                    emit_progress(
                        app,
                        started,
                        &streamed,
                        &mut sampled,
                        &mut sampled_bytes,
                        &mut rate,
                        &mut quote,
                        done,
                        total,
                        bytes,
                        total_bytes,
                        &latest,
                    );
                }
            }
        }
    }

    // A worker that panicked never reported its file. It is one that did not
    // arrive, not one that was never there.
    while let Some(joined) = pool.join_next().await {
        // After Stop, that is idevice's debug assert on a phone that went
        // away mid-close (see `Lost::add`).
        if joined.is_err() {
            lost.add(
                "",
                "the copy stopped unexpectedly".into(),
                cancel.load(Ordering::Relaxed),
            );
        }
    }

    if !pending.is_empty() {
        let batch = std::mem::take(&mut pending);
        let lib = library.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&Media> = batch.iter().collect();
            lib.lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_all(&refs)
        })
        .await
        .doing("cannot record the import");
        match res {
            Ok(Ok(())) => {}
            Ok(Err(reason)) | Err(reason) => {
                fatal.get_or_insert(reason);
            }
        }
    }

    if !metadata_done.is_empty() {
        let batch = std::mem::take(&mut metadata_done);
        let lib = library.clone();
        let res = tokio::task::spawn_blocking(move || {
            lib.lock()
                .unwrap_or_else(|e| e.into_inner())
                .mark_metadata_migrated(&batch)
        })
        .await
        .doing("cannot record metadata progress");
        match res {
            Ok(Ok(())) => {}
            Ok(Err(reason)) | Err(reason) => {
                fatal.get_or_insert(reason);
            }
        }
    }

    timing.log(
        destination,
        done,
        streamed.load(Ordering::Relaxed),
        started.elapsed(),
    );

    let end = ending(fatal, full, cancel.load(Ordering::Relaxed));
    let trouble = lost.trouble();

    Ok(Report {
        imported,
        updated,
        bytes: copied_bytes,
        seconds: started.elapsed().as_secs(),
        end,
        newest: Batch::of(landed).newest,
        udid: udid.to_string(),
        // One unreadable file is not a reason to abandon the other nine
        // thousand, so what it was is reported at the end of the run.
        trouble,
    })
}

/// The files that did not arrive: how many, and the first, by name, with what
/// it said. Which file, and what it said, is the difference between one bad
/// photo and a phone that locked halfway through.
#[derive(Default)]
struct Lost {
    failed: usize,
    first: Option<(String, String)>,
}

impl Lost {
    /// One file that did not arrive. After Stop it is not lost: the stop
    /// broke it off, the phone still has all of it, and the folder takes it
    /// next time. Nor after a broken folder, which raises the stop flag too
    /// and is said once, as the run's end.
    fn add(&mut self, name: &str, reason: String, stopped: bool) {
        if stopped {
            return;
        }

        self.failed += 1;
        self.first.get_or_insert_with(|| (name.to_string(), reason));
    }

    fn trouble(self) -> Option<Trouble> {
        let failed = self.failed;
        self.first.map(|(name, reason)| Trouble {
            failed,
            name,
            reason,
        })
    }
}

/// The file whose lock says an import is writing into the folder.
const FOLDER_LOCK: &str = ".rollport-lock";

/// Take the folder for this import: Err while another import holds it. The
/// lock is the system's, so it never outlives its holder. A folder that
/// cannot be locked at all — some network shares — is imported into without.
fn lock_folder(destination: &Path) -> Result<Option<fs::File>, String> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(destination.join(FOLDER_LOCK))
        .doing("cannot write into the folder")?;

    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => {
            Err("Another import is writing into this folder. Import again once it is done.".into())
        }
        Err(fs::TryLockError::Error(_)) => Ok(None),
    }
}

/// How a run ended. A broken folder also raises the stop flag, and a disk
/// that filled up is worth saying over a Stop: either is the news.
fn ending(fatal: Option<String>, full: bool, stopped: bool) -> End {
    match fatal {
        Some(reason) => End::Failed { reason },
        None if full => End::Full,
        None if stopped => End::Stopped,
        None => End::Done,
    }
}

/// Whether a file is worth another attempt. Only one that failed by itself:
/// a folder or a disk that failed it would fail every other file the same way.
fn worth_again(outcome: &Result<Copied, Failed>) -> bool {
    matches!(outcome, Err(Failed::File(_)))
}

/// A size as a person reads it, for the one sentence Rust writes with one.
fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

    // One decimal below 10 of a unit, as it rounds: 9.96 MB is "10 MB".
    let shown = |size: f64, unit: usize| {
        let places = usize::from(size < 9.95 && unit > 0);
        format!("{size:.places$}")
    };

    let mut size = n as f64;
    let mut unit = 0;

    // The next unit once the number would show as 1000: "1.0 MB", not
    // "1000 KB". The window says sizes the same way (`size` in flow.ts).
    while shown(size, unit)
        .parse::<f64>()
        .is_ok_and(|shown| shown >= 1000.0)
        && unit < UNITS.len() - 1
    {
        size /= 1000.0;
        unit += 1;
    }

    // A no-break space: the number and its unit never land on two lines.
    format!("{}\u{a0}{}", shown(size, unit), UNITS[unit])
}

/// The name a file is copied under until it is whole: where it lives on the
/// phone, which no other file shares, and this process, because another copy
/// of the app may be fetching the same photo into the same folder.
fn scratch_name(path: &str) -> String {
    format!(
        ".{}.{}.part",
        path.trim_start_matches('/').replace('/', "_"),
        std::process::id()
    )
}

/// How long a scratch file sits untouched before it belongs to nobody. A copy
/// writes to its file every fraction of a second, and a read that stalls
/// longer than PATIENCE fails and takes its file with it.
const ABANDONED: Duration = Duration::from_secs(10 * 60);

/// A run that was killed rather than stopped — the app quit, the machine went
/// down — leaves its scratch files behind, and one of them can be four
/// gigabytes. They are hidden, so nothing else will ever mention them. Only
/// the abandoned ones go: another window may be importing into this folder,
/// and a network drive may not honour a lock that would have kept it out.
fn sweep(destination: &Path) {
    let Ok(entries) = fs::read_dir(destination) else {
        return;
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();

        // Ours, and not a download of somebody else's. Asked first: with a
        // flat layout every photo in the library is in this listing.
        if !(name.starts_with(".DCIM_") && name.ends_with(".part")) {
            continue;
        }

        // Asked of the file: on Windows the listing's time can be stale.
        let abandoned = fs::metadata(entry.path())
            .and_then(|meta| meta.modified())
            .is_ok_and(|when| when.elapsed().is_ok_and(|age| age > ABANDONED));

        if abandoned {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// What became of one file.
pub enum Copied {
    /// Fetched from the phone.
    Fetched,
    /// Already on disk under the name this layout gives it, so nothing was
    /// fetched — but the folder had not recorded it, and now can.
    Already,
}

/// Why one file did not arrive, and whether the run can go on without it.
#[derive(Debug)]
pub enum Failed {
    /// This file, this time. Another go may work, and the rest of the camera
    /// roll is still worth copying.
    File(String),
    /// The folder or the disk it sits on. Every other file would fail the same
    /// way, so there is nothing to be had from trying nine thousand more.
    Folder(String),
    /// The file would leave the disk too full. The run stops here, and the
    /// rest waits for space.
    Full,
}

/// Anything the folder end of a copy says is the end of the run.
trait Local<T> {
    fn on_disk(self, what: &str) -> Result<T, Failed>;
}

impl<T> Local<T> for Result<T, std::io::Error> {
    fn on_disk(self, what: &str) -> Result<T, Failed> {
        self.map_err(|e| match e.kind() {
            // The disk filled while the file was written, by something else or
            // past what the room check saw: the same as not fitting at all.
            std::io::ErrorKind::StorageFull => Failed::Full,
            _ => {
                let detail = match e.raw_os_error() {
                    // Windows localizes this message, but the meaning is stable
                    // and the app UI is otherwise English.
                    Some(1006) =>
                        "the destination volume changed while the file was open (Windows error 1006)"
                            .to_string(),
                    Some(code) => format!("OS error {code}"),
                    None => "the operating system rejected the file operation".to_string(),
                };
                Failed::Folder(format!("{what}: {detail}"))
            }
        })
    }
}

#[allow(clippy::too_many_arguments)]
async fn copy(
    afc: &mut AfcClient,
    file: &Media,
    destination: &Path,
    layout: &str,
    album: Option<&str>,
    is_network: bool,
    export_format: ExportFormat,
    staging: &Path,
    cancel: &Arc<AtomicBool>,
    streamed: &AtomicU64,
    held: &Mutex<u64>,
    room_cache: &Mutex<RoomCache>,
    dir_index: &Mutex<DirIndex>,
    metadata_writer: Option<&MetadataWriter>,
    metadata_settings: MetadataSettings,
    metadata_existing: bool,
    timing: &Arc<Timing>,
    made: &Mutex<HashSet<PathBuf>>,
) -> Result<Copied, Failed> {
    let mut at = Instant::now();
    let name = name_of(&file.path);
    let mut rendered = render_with_album(layout, name, local(file.taken()), album);
    let convert_ext = export_format.extension();
    let should_convert = convert_ext.is_some()
        && !metadata_existing
        && matches!(extension(&file.path).as_deref(), Some("heic" | "heif"));
    if should_convert
        && let Some(ext) = convert_ext
        && let Some((stem_part, _)) = rendered.rsplit_once('.')
    {
        rendered = format!("{stem_part}.{ext}");
    }

    // A layout is checked before a folder is allowed to keep it, but one may
    // have been written into rollport-library.db by hand or by an older run. Leaving the
    // file on the phone and saying why beats writing outside the folder.
    if check_name(&rendered).is_err() {
        return Err(Failed::Folder(
            "the naming pattern gives this file no name in the folder".into(),
        ));
    }

    let target = destination.join(rendered);

    // A layout with slashes in it means folders that may not exist yet.
    // Asked once per folder per run: on a network drive each question is a
    // trip, and every file in a folder would ask it again.
    if let Some(parent) = target.parent() {
        let known = made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(parent);
        if !known {
            fs::create_dir_all(parent).on_disk("cannot make the folder")?;
            made.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(parent.to_path_buf());
        }
    }

    // The name is derived from the file, so a file we copied before lands on
    // the name it already has. Size alone is not enough to say it is the same
    // file — two shots can share a name and a size under the {name} layout —
    // so the capture time has to match too, and we set that on every copy.
    // The legacy CLI never made this claim at all; it suffixed and downloaded
    // again. This is that, minus re-downloading what is demonstrably here.
    if existing_target(
        &target,
        file.size,
        file.mtime.and_utc().timestamp(),
        metadata_existing || metadata_needed(file, metadata_settings),
        dir_index,
    )
    .is_some()
    {
        // Already in the folder: skipped as it is. Metadata is written only
        // on a fresh copy, so a resumed run does not re-touch every file.
        Timing::add(&timing.check, at);
        return Ok(Copied::Already);
    }
    at = Timing::add(&timing.check, at);

    // Room for this file beside the ones still arriving, held until it is
    // whole or gone. Use a short-TTL cache so network drives are not queried
    // on every single file.
    let mut force_room_check = false;
    let mut room_held = loop {
        let available = room_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(destination, force_room_check);
        match Held::take(held, available, file.size) {
            Ok(room_held) => break room_held,
            Err(arriving) if arriving > 0 => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Failed::File("stopped".into()));
                }
                force_room_check = true;
                tokio::time::sleep(BACKOFF).await;
            }
            Err(_) => {
                if !force_room_check {
                    force_room_check = true;
                    continue;
                }
                return Err(Failed::Full);
            }
        }
    };
    at = Timing::add(&timing.room, at);
    timing.fetched.fetch_add(1, Ordering::Relaxed);

    // Nothing half-written survives a failure. `Partial` removes the file on
    // any early return, and is disarmed once the file is whole.
    struct Partial(Option<PathBuf>);

    impl Drop for Partial {
        fn drop(&mut self) {
            if let Some(path) = &self.0 {
                let _ = fs::remove_file(path);
            }
        }
    }

    let mut clean = Partial(None);
    let metadata_writer = metadata_writer.filter(|_| metadata_needed(file, metadata_settings));
    let use_staging = is_network || metadata_writer.is_some() || should_convert;

    let (write_path, direct_file) = if use_staging {
        (staging.join(scratch_name(&file.path)), None)
    } else {
        let (path, created) = claim(target.clone())?;
        clean.0 = Some(path.clone());
        (path, Some(created))
    };
    let _clean_staged = if use_staging {
        Partial(Some(write_path.clone()))
    } else {
        Partial(None)
    };

    let mut handle = within_timeout(
        CONNECT_PATIENCE,
        "cannot open the file on the iPhone",
        afc.open(&*file.path, AfcFopenMode::RdOnly),
    )
    .await
    .map_err(Failed::File)?;
    Timing::add(&timing.open, at);

    // Every way out of the read closes the handle. idevice asserts when a file
    // descriptor is dropped unclosed, so a `?` straight out of the loop is a
    // panicked worker in a dev build and a leaked descriptor in the one we
    // ship — and either way a file that is never reported, which is how a run
    // that ran out of disk finished saying nothing went wrong.
    let mtime = SystemTime::from(file.mtime.and_utc());
    let read: Result<u64, Failed> = async {
        let mut sink = match direct_file {
            Some(file) => tokio::fs::File::from_std(file),
            None => tokio::fs::File::create(&write_path)
                .await
                .on_disk("cannot write the file")?,
        };
        let mut at = Instant::now();
        loop {
            // Between files is too late to stop when the file is a four-gigabyte
            // video. What has arrived of it goes when `Partial` does.
            if cancel.load(Ordering::Relaxed) {
                return Err(Failed::File("stopped".into()));
            }

            let bytes = within("cannot read the file", handle.read_n(CHUNK))
                .await
                .map_err(Failed::File)?;
            at = Timing::add(&timing.read, at);

            if bytes.is_empty() {
                break;
            }

            sink.write_all(&bytes)
                .await
                .on_disk("cannot write the file")?;
            at = Timing::add(&timing.write, at);
            streamed.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }

        // write_all only fills tokio's buffer: the last chunk's error arrives
        // here or nowhere, and on a full disk that chunk is the short one.
        sink.flush().await.on_disk("cannot write the file")?;

        Timing::add(&timing.write, at);

        // What the disk holds, not what the phone sent.
        let sink = sink.into_std().await;
        let written = sink.metadata().on_disk("cannot write the file")?.len();
        if !use_staging {
            let _ = sink.set_modified(mtime);
        }
        Ok(written)
    }
    .await;

    at = Instant::now();
    let closed = within_timeout(CLOSE_PATIENCE, "cannot close the file", handle.close())
        .await
        .map_err(Failed::File);
    Timing::add(&timing.close, at);

    // What went wrong with the file first, and only then what went wrong with
    // letting go of it.
    let written = read?;
    closed?;

    // A short read or a short write is a truncated photo. Cheaper to catch
    // here than to leave a half file behind under a name that says it is whole.
    if written != file.size {
        return Err(Failed::File(format!(
            "only {} of {} arrived",
            bytes(written),
            bytes(file.size)
        )));
    }

    let mut converted_cleanup = Partial(None);
    let upload_source = if should_convert {
        let ext = convert_ext.unwrap_or("jpg");
        let converted = staging.join(format!("{}.{ext}", scratch_name(&file.path)));
        converted_cleanup.0 = Some(converted.clone());
        let src = write_path.clone();
        let dst = converted.clone();
        tokio::task::spawn_blocking(move || convert_heic(&src, &dst, export_format))
            .await
            .map_err(|e| Failed::File(format!("HEIC conversion stopped: {e}")))?
            .map_err(Failed::File)?;
        converted
    } else {
        write_path.clone()
    };

    // Apply metadata AFTER conversion so EXIF fields survive JPEG/PNG re-encoding.
    if let Some(metadata_writer) = metadata_writer {
        metadata_writer
            .apply(
                &upload_source,
                &file.metadata,
                metadata_settings,
                timing.clone(),
            )
            .await
            .map_err(|reason| Failed::File(format!("cannot write metadata: {reason}")))?;
    }

    if use_staging {
        // The upload: the finished file, once, under its real name. No sync_data:
        // on a network drive it cost more than the copy itself, and until the run
        // records the file the photo is still on the phone.
        at = Instant::now();
        let (path, sink) = claim(target)?;
        clean.0 = Some(path);
        let copied = copy_staged_chunked(upload_source, sink, mtime, cancel.clone())
            .await
            .map_err(|e| match e {
                StageCopyError::Stopped => Failed::File("stopped".into()),
                StageCopyError::Io(io) => Err::<(), _>(io)
                    .on_disk("cannot write the file")
                    .unwrap_err(),
                StageCopyError::Join(msg) => Failed::File(format!("upload stopped: {msg}")),
            })?;
        room_held.wrote(copied);
        room_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .consumed(copied);
        at = Timing::add(&timing.stage, at);
    } else {
        room_held.wrote(written);
        room_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .consumed(written);
    }

    // Whole: it stays.
    clean.0 = None;
    Timing::add(&timing.publish, at);

    Ok(Copied::Fetched)
}

#[cfg(target_os = "macos")]
fn convert_heic(source: &Path, dest: &Path, format: ExportFormat) -> Result<(), String> {
    let target_fmt = match format {
        ExportFormat::Png => "png",
        _ => "jpeg",
    };
    let mut cmd = Command::new("sips");
    cmd.args(["-s", "format", target_fmt]);
    if format == ExportFormat::Jpeg {
        cmd.args(["-s", "formatOptions", "92"]);
    }
    let output = cmd
        .args([
            &*source.to_string_lossy(),
            "--out",
            &*dest.to_string_lossy(),
        ])
        .output()
        .doing("cannot run sips for HEIC conversion")?;
    if !output.status.success() {
        return Err(format!(
            "HEIC conversion failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn convert_heic(source: &Path, dest: &Path, format: ExportFormat) -> Result<(), String> {
    let src = source.to_string_lossy().replace('\'', "''");
    let dst = dest.to_string_lossy().replace('\'', "''");
    let encoder_setup = match format {
        ExportFormat::Png => "$enc = New-Object System.Windows.Media.Imaging.PngBitmapEncoder;",
        _ => {
            "$enc = New-Object System.Windows.Media.Imaging.JpegBitmapEncoder; $enc.QualityLevel = 92;"
        }
    };
    let script = format!(
        "Add-Type -AssemblyName PresentationCore; \
         $in = [System.IO.File]::OpenRead('{src}'); \
         try {{ \
           $dec = [System.Windows.Media.Imaging.BitmapDecoder]::Create($in, [System.Windows.Media.Imaging.BitmapCreateOptions]::PreservePixelFormat, [System.Windows.Media.Imaging.BitmapCacheOption]::OnLoad); \
           {encoder_setup} \
           $enc.Frames.Add([System.Windows.Media.Imaging.BitmapFrame]::Create($dec.Frames[0])); \
           $out = [System.IO.File]::Create('{dst}'); \
           try {{ $enc.Save($out) }} finally {{ $out.Dispose() }} \
         }} finally {{ $in.Dispose() }}"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .doing("cannot start PowerShell for HEIC conversion")?;
    if !output.status.success() || !dest.is_file() {
        return Err(
            "HEIC conversion failed (install the HEIF Image Extensions from Microsoft Store, or switch Output format to Original)"
                .into(),
        );
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn convert_heic(_source: &Path, _dest: &Path, _format: ExportFormat) -> Result<(), String> {
    Err("HEIC conversion is not available on this platform yet".into())
}

enum StageCopyError {
    Stopped,
    Io(std::io::Error),
    Join(String),
}

async fn copy_staged_chunked(
    source_path: PathBuf,
    mut sink: fs::File,
    mtime: SystemTime,
    cancel: Arc<AtomicBool>,
) -> Result<u64, StageCopyError> {
    let copied = tokio::task::spawn_blocking(move || -> Result<u64, StageCopyError> {
        let mut source = BufReader::with_capacity(
            CHUNK,
            fs::File::open(source_path).map_err(StageCopyError::Io)?,
        );
        let mut buf = vec![0u8; CHUNK];
        let mut total = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(StageCopyError::Stopped);
            }
            let n = source.read(&mut buf).map_err(StageCopyError::Io)?;
            if n == 0 {
                break;
            }
            sink.write_all(&buf[..n]).map_err(StageCopyError::Io)?;
            total += n as u64;
        }
        let _ = sink.set_modified(mtime);
        Ok(total)
    })
    .await
    .map_err(|e| StageCopyError::Join(e.to_string()))??;
    Ok(copied)
}

/// The target itself, then the target suffixed _1, _2 and so on.
fn numbered(target: &Path, n: usize) -> PathBuf {
    if n == 0 {
        return target.to_path_buf();
    }

    let stem = target.file_stem().unwrap_or_default().to_string_lossy();
    let mut name = format!("{stem}_{n}");

    if let Some(extension) = target.extension() {
        name.push('.');
        name.push_str(&extension.to_string_lossy());
    }

    target.with_file_name(name)
}

fn existing_target(
    target: &Path,
    size: u64,
    mtime: i64,
    allow_size_change: bool,
    dir_index: &Mutex<DirIndex>,
) -> Option<PathBuf> {
    let matches = |candidate: &Path| {
        let metadata = fs::metadata(candidate).ok()?;
        if !metadata.is_file()
            || (!allow_size_change && metadata.len() != size)
            || metadata
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs() as i64
                != mtime
        {
            return None;
        }
        Some(candidate.to_path_buf())
    };

    if let Some(existing) = matches(target) {
        return Some(existing);
    }
    if !allow_size_change {
        return None;
    }

    let parent = target.parent()?;
    let stem = target.file_stem()?.to_str()?;
    let extension = target.extension().and_then(|extension| extension.to_str());
    let candidates = dir_index
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .candidates(parent, stem, extension);

    candidates.into_iter().find(|candidate| {
        let Some(candidate_stem) = candidate.file_stem().and_then(|stem| stem.to_str()) else {
            return false;
        };
        let suffixed = candidate_stem
            .strip_prefix(&format!("{stem}_"))
            .is_some_and(|suffix| {
                !suffix.is_empty() && suffix.chars().all(|character| character.is_ascii_digit())
            });
        (candidate_stem == stem || suffixed) && matches(candidate).is_some()
    })
}

/// One file's share of the room on the disk, from before its first byte
/// until it is whole or gone.
/// `held` is what the files arriving have still to write: what they have
/// written, the room on the disk already counts.
struct Held<'a> {
    held: &'a Mutex<u64>,
    left: u64,
}

impl<'a> Held<'a> {
    /// Err when the file does not fit beside the ones arriving, with what
    /// they have still to write: none, and it does not fit at all.
    fn take(held: &'a Mutex<u64>, room: u64, size: u64) -> Result<Self, u64> {
        let mut total = held.lock().unwrap_or_else(|e| e.into_inner());

        if total.saturating_add(size) > room {
            return Err(*total);
        }

        *total += size;
        Ok(Self { held, left: size })
    }

    /// These bytes are on the disk now, and in the room it reports.
    fn wrote(&mut self, bytes: u64) {
        let bytes = bytes.min(self.left);
        self.left -= bytes;
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) -= bytes;
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        *self.held.lock().unwrap_or_else(|e| e.into_inner()) -= self.left;
    }
}

/// A name nothing else has taken, suffixed _1, _2 and so on. Taken by making
/// the file, not by finding the name free: two workers asking the same question
/// a moment apart both hear yes, and the second one lands on the first one's
/// photo. Creating it is the question and the answer in one step.
pub fn claim(target: PathBuf) -> Result<(PathBuf, fs::File), Failed> {
    for n in 0.. {
        let candidate = numbered(&target, n);

        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(created) => return Ok((candidate, created)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Failed::Folder(format!("cannot write the file: {e}"))),
        }
    }

    unreachable!()
}

pub const RETRY: Duration = Duration::from_secs(1);

/// How long usbmuxd may list no phone while one is on the cable before it
/// counts as hung: udev starts it within about a second of the plug.
const SILENT: Duration = Duration::from_secs(5);

/// Whether the USB bus holds an iPhone, iPad or iPod, read from sysfs. Where
/// there is no sysfs, as on a Mac or Windows, never.
fn iphone_on_usb() -> bool {
    let Ok(devices) = fs::read_dir("/sys/bus/usb/devices") else {
        return false;
    };
    devices.flatten().any(|device| {
        let read = |name| fs::read_to_string(device.path().join(name)).unwrap_or_default();
        is_iphone(read("idVendor").trim(), read("idProduct").trim())
    })
}

/// The products usbmuxd's own udev rule starts it for: 05ac:12[9a]x and
/// 05ac:190[1-5]. A Mac's built-in keyboard is Apple too, and is not one.
fn is_iphone(vendor: &str, product: &str) -> bool {
    let product = product.to_ascii_lowercase();
    let bytes = product.as_bytes();
    vendor.eq_ignore_ascii_case("05ac")
        && bytes.len() == 4
        && bytes[3].is_ascii_hexdigit()
        && (product.starts_with("129")
            || product.starts_with("12a")
            || (product.starts_with("190") && (b'1'..=b'5').contains(&bytes[3])))
}

/// How often a phone that waits for trust is asked again. Fast enough to feel
/// immediate once a cable is plugged in or the phone is unlocked.
const ASK_AGAIN: Duration = Duration::from_millis(1500);

pub fn watch(app: AppHandle) {
    let mut known = HashMap::new();

    loop {
        // A new runtime each time, so a panic leaves nothing of the last one
        // running: dropping it cancels every ask.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build the usbmuxd runtime");

        match std::panic::catch_unwind(AssertUnwindSafe(|| {
            runtime.block_on(watch_once(&app, &mut known))
        })) {
            Ok(Ok(())) => {}
            // On Linux, udev starts usbmuxd when an iPhone is plugged in and
            // stops it after the last one leaves: silence there means no phone.
            #[cfg(target_os = "linux")]
            Ok(Err(_)) if !iphone_on_usb() => heard(&app, Devices::Listed(Vec::new())),
            Ok(Err(reason)) => heard(&app, Devices::Unavailable { reason }),
            Err(panic) => heard(
                &app,
                Devices::Unavailable {
                    reason: format!("the iPhone watcher failed: {}", said(panic)),
                },
            ),
        }

        std::thread::sleep(RETRY);
    }
}

async fn watch_once(app: &AppHandle, known: &mut HashMap<String, Device>) -> Result<(), String> {
    // USBMUXD_SOCKET_ADDRESS moves every connection, as it does for
    // libimobiledevice's tools.
    let addr = UsbmuxdAddr::from_env_var().doing("bad usbmuxd address")?;
    let mut muxer = tokio::time::timeout(MUX_PATIENCE, addr.connect(0))
        .await
        .map_err(|_| "usbmuxd did not answer".to_string())?
        .doing("usbmuxd is unreachable")?;
    // Take a snapshot before listening. It prevents a listener reconnect from
    // briefly making an already attached phone look disconnected.
    let devices = tokio::time::timeout(MUX_PATIENCE, muxer.get_devices())
        .await
        .map_err(|_| "usbmuxd did not answer".to_string())?
        .doing("usbmuxd is unreachable")?;
    let mut events = tokio::time::timeout(MUX_PATIENCE, muxer.listen())
        .await
        .map_err(|_| "usbmuxd did not answer".to_string())?
        .doing("usbmuxd is unreachable")?;

    // Each attached phone with its status once known. Asks run beside this
    // loop, so an unplug is heard while a phone is still being asked.
    let mut roster: Vec<(u32, String, Option<Device>, AbortHandle)> = Vec::new();
    let mut pending_disconnects: HashMap<String, Instant> = HashMap::new();
    let mut asks = JoinSet::new();
    let (answer, mut answers) = tokio::sync::mpsc::unbounded_channel();
    let mut check = tokio::time::interval(SILENT);
    let mut grace_tick = tokio::time::interval(Duration::from_millis(250));
    grace_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let wifi_epoch = WIFI_EPOCH.load(Ordering::Relaxed);
    let mut alone = false;

    for device in devices
        .into_iter()
        .filter(|device| device.connection_type == Connection::Usb || wifi_allowed())
    {
        let id = device.device_id;
        let udid = device.udid.clone();
        if roster.iter().any(|(_, existing, ..)| existing == &udid) {
            continue;
        }
        let cached = known.get(&udid).cloned();
        roster.push((id, udid, cached, asks.spawn(ask(device, answer.clone()))));
    }
    heard(
        app,
        Devices::Listed(
            roster
                .iter()
                .filter_map(|(_, _, status, _)| status.clone())
                .collect(),
        ),
    );

    const DISCONNECT_GRACE: Duration = Duration::from_millis(1500);

    loop {
        tokio::select! {
            // usbmuxd can hang and still take connections, listing nothing:
            // an iPhone on the cable and none listed, twice in a row, is that.
            _ = check.tick() => {
                let was = alone;
                alone = roster.is_empty() && pending_disconnects.is_empty() && iphone_on_usb();
                if was && alone {
                    heard(app, Devices::Unavailable { reason: "usbmuxd lists no iPhone, but one is plugged in".into() });
                }
                continue;
            }
            _ = grace_tick.tick() => {
                // Immediately refresh the device roster when the Wi-Fi toggle changes.
                if WIFI_EPOCH.load(Ordering::Relaxed) != wifi_epoch {
                    return Ok(());
                }
                if pending_disconnects.is_empty() {
                    continue;
                }
                let expired: Vec<String> = pending_disconnects
                    .iter()
                    .filter(|(_, at)| at.elapsed() >= DISCONNECT_GRACE)
                    .map(|(udid, _)| udid.clone())
                    .collect();
                if expired.is_empty() {
                    continue;
                }
                for udid in expired {
                    pending_disconnects.remove(&udid);
                }
            }
            event = events.next() => match event {
                // A phone that is also paired over Wi-Fi is attached twice, once
                // per transport, under one udid. This app imports over the
                // cable, and the window would list the same phone twice.
                Some(Ok(UsbmuxdListenEvent::Connected(device)))
                    if device.connection_type != Connection::Usb && !wifi_allowed() => continue,
                Some(Ok(UsbmuxdListenEvent::Connected(device))) => {
                    let id = device.device_id;
                    let udid = device.udid.clone();
                    pending_disconnects.remove(&udid);
                    if !roster.iter().any(|(attached, existing, ..)| *attached == id || existing == &udid) {
                        let cached = known.get(&udid).cloned();
                        roster.push((id, udid, cached, asks.spawn(ask(device, answer.clone()))));
                    }
                    continue;
                }
                Some(Ok(UsbmuxdListenEvent::Disconnected(id))) => {
                    let mut dropped_ready: Option<String> = None;
                    roster.retain(|(attached, udid, status, asking)| {
                        let stays = *attached != id;
                        if !stays {
                            asking.abort();
                            if matches!(status, Some(Device::Ready { .. })) {
                                dropped_ready = Some(udid.clone());
                            }
                        }
                        stays
                    });
                    // Wait briefly before reporting a disconnect for a ready phone:
                    // brief USB re-enumerations should not abort an active copy.
                    if let Some(udid) = dropped_ready {
                        pending_disconnects.insert(udid, Instant::now());
                        continue;
                    }
                }
                Some(Err(e)) => return Err(format!("usbmuxd is unreachable: {e}")),
                None => return Ok(()),
            },
            Some((id, status)) = answers.recv() => {
                // usbmuxd gives a new id on every attach, so an answer from a
                // phone that has left finds nothing here.
                let Some(entry) = roster.iter_mut().find(|(attached, ..)| *attached == id) else {
                    continue;
                };
                if matches!(status, Device::Ready { .. }) {
                    pending_disconnects.remove(status.udid());
                    known.insert(status.udid().to_string(), status.clone());
                }
                entry.2 = Some(status);
            }
        }

        // A JoinSet keeps each finished ask until it is joined.
        while asks.try_join_next().is_some() {}

        let mut listed: Vec<Device> = roster
            .iter()
            .filter_map(|(_, _, status, _)| status.clone())
            .collect();
        // Keep ready devices that are within the disconnect grace window visible
        // so transient USB glitches do not immediately stop an active import.
        for udid in pending_disconnects.keys() {
            if !listed.iter().any(|device| device.udid() == udid)
                && let Some(cached) = known.get(udid)
            {
                listed.push(cached.clone());
            }
        }

        heard(app, Devices::Listed(listed));
    }
}

/// Land what usbmuxd said, and read the phone it made ready.
fn heard(app: &AppHandle, devices: Devices) {
    follow(app, with(app, |state| state.devices(devices)))
}

/// Ask one phone for its status, and again while a person can still answer it
/// on the phone: trust is granted there and usbmuxd says nothing about it.
async fn ask(device: UsbmuxdDevice, answer: UnboundedSender<(u32, Device)>) {
    loop {
        let status = status_of(&device).await;
        let again = asks_again(&status);

        if answer.send((device.device_id, status)).is_err() || !again {
            return;
        }

        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// A phone worth asking again. One that refused trust only asks again once it
/// is plugged in again, and every question is a fresh pairing request.
fn asks_again(status: &Device) -> bool {
    matches!(status, Device::Waiting { need, .. } if *need != Need::Replug)
}

async fn status_of(device: &UsbmuxdDevice) -> Device {
    match describe(device).await {
        Ok((name, version)) => Device::Ready {
            udid: device.udid.clone(),
            name,
            version,
        },
        Err(need) => Device::Waiting {
            udid: device.udid.clone(),
            need,
        },
    }
}

/// The device's name and iOS version, from one lockdown session.
pub async fn describe(device: &UsbmuxdDevice) -> Result<(String, String), Need> {
    let addr = UsbmuxdAddr::from_env_var().doing("bad usbmuxd address")?;
    let provider = device.to_provider(addr, "rollport");

    // Without a trusted pairing there is no pairing file. macOS writes one when
    // Finder meets the phone and the Apple service does it on Windows, but
    // nothing does on Linux, and nothing does anywhere once trust has been
    // reset. So when there is none we ask for it ourselves, which is the thing
    // that puts the Trust prompt on the phone.
    let pairing = match tokio::time::timeout(HANDSHAKE_PATIENCE, provider.get_pairing_file()).await
    {
        Ok(Ok(pairing)) => pairing,
        _ => trust(device).await?,
    };

    let mut lockdown = within_timeout(
        HANDSHAKE_PATIENCE,
        "lockdown refused the connection",
        LockdownClient::connect(&provider),
    )
    .await?;

    // A record usbmuxd still holds but the phone has forgotten — trust reset on
    // the phone, or a record carried over from another machine. Lockdown says
    // InvalidHostID and will go on saying it every few seconds for ever, so
    // the record is asked for again, which is what puts the prompt back.
    let refused =
        match tokio::time::timeout(HANDSHAKE_PATIENCE, lockdown.start_session(&pairing)).await {
            Ok(Ok(_)) => None,
            Ok(Err(refused)) => Some(refused),
            Err(_) => {
                return Err(Need::from(
                    "lockdown refused the session: the iPhone stopped responding".to_string(),
                ));
            }
        };

    if let Some(refused) = refused {
        // Trusted, but locked: the same ask as a locked phone that has not
        // paired yet, not a failure.
        if matches!(refused, IdeviceError::PasswordProtected) {
            return Err(Need::Unlock);
        }
        if !matches!(refused, IdeviceError::InvalidHostID) {
            return Err(format!("lockdown refused the session: {refused}").into());
        }

        let pairing = trust(device).await?;

        lockdown = within_timeout(
            HANDSHAKE_PATIENCE,
            "lockdown refused the connection",
            LockdownClient::connect(&provider),
        )
        .await?;

        within_timeout(
            HANDSHAKE_PATIENCE,
            "lockdown refused the session",
            lockdown.start_session(&pairing),
        )
        .await?;
    }

    let name = value(&mut lockdown, "DeviceName").await?;
    let version = value(&mut lockdown, "ProductVersion").await?;

    Ok((name, version))
}

/// Ask the phone to trust this computer, and keep its answer.
///
/// The prompt this raises is answered by a person holding the phone, so this
/// asks once and reports what the phone said rather than standing there
/// waiting: the watcher comes back in a moment and asks again. What comes back
/// goes to usbmuxd, so the trust granted here is the trust every later run and
/// every other tool on this computer sees.
async fn trust(device: &UsbmuxdDevice) -> Result<PairingFile, Need> {
    let addr = UsbmuxdAddr::from_env_var().doing("bad usbmuxd address")?;
    let mut muxer = within_timeout(MUX_PATIENCE, "usbmuxd is unreachable", addr.connect(0)).await?;
    let provider = device.to_provider(addr, "rollport");

    // usbmuxd's own name for this computer. Using it as the host identity makes
    // the pairing the same on every run without the app having to remember
    // anything of its own.
    let buid = within_timeout(
        MUX_PATIENCE,
        "usbmuxd gave no host identity",
        muxer.get_buid(),
    )
    .await?;

    let mut lockdown = within_timeout(
        HANDSHAKE_PATIENCE,
        "lockdown refused the connection",
        LockdownClient::connect(&provider),
    )
    .await?;

    match tokio::time::timeout(TRUST, lockdown.pair_once(&buid, &buid, None)).await {
        Ok(Ok(pairing)) => {
            let record = pairing
                .clone()
                .serialize()
                .doing("cannot read the pairing back")?;

            within_timeout(
                MUX_PATIENCE,
                "usbmuxd would not save the pairing",
                muxer.save_pair_record(&device.udid, record),
            )
            .await?;

            Ok(pairing)
        }
        Ok(Err(refused)) => Err(need_of(Some(refused))),
        Err(_) => Err(need_of(None)),
    }
}

/// What a phone that would not pair asks of the person: its refusal, or None
/// when it gave no answer in time.
fn need_of(refused: Option<IdeviceError>) -> Need {
    match refused {
        // The prompt is on the phone and nobody has answered it yet, or not
        // in time. The watcher asks again.
        Some(IdeviceError::PairingDialogResponsePending) | None => Need::Trust,
        // Refused: the phone asks again only after a replug.
        Some(IdeviceError::UserDeniedPairing) => Need::Replug,
        // A locked phone cannot show the prompt.
        Some(IdeviceError::PasswordProtected) => Need::Unlock,
        Some(e) => format!("the iPhone would not pair: {e}").into(),
    }
}

pub async fn value(lockdown: &mut LockdownClient, key: &str) -> Result<String, String> {
    within_timeout(
        HANDSHAKE_PATIENCE,
        &format!("lockdown gave no {key}"),
        lockdown.get_value(Some(key), None),
    )
    .await?
    .into_string()
    .ok_or_else(|| format!("{key} was not a string"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_products_usbmuxd_serves_count_as_an_iphone() {
        assert!(is_iphone("05ac", "12a8")); // iPhone
        assert!(is_iphone("05AC", "129A")); // older iPad, upper case
        assert!(is_iphone("05ac", "1905"));
        assert!(!is_iphone("05ac", "1906"));
        assert!(!is_iphone("05ac", "0262")); // a MacBook's own keyboard
        assert!(!is_iphone("05ac", "8600")); // T1 chip: usbmuxd, but no photos
        assert!(!is_iphone("1234", "12a8"));
        assert!(!is_iphone("05ac", "12a"));
    }

    #[test]
    fn a_disk_that_fills_while_writing_is_full_not_failed() {
        let full: Result<(), std::io::Error> =
            Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
        assert!(matches!(
            full.on_disk("cannot write the file"),
            Err(Failed::Full)
        ));

        let denied: Result<(), std::io::Error> =
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(matches!(
            denied.on_disk("cannot write the file"),
            Err(Failed::Folder(_))
        ));
    }

    #[test]
    fn a_file_holds_its_room_until_it_is_whole_or_gone() {
        let held = Mutex::new(0);

        // More than the disk can give, with nothing arriving: it does not fit.
        assert_eq!(Held::take(&held, 100, 101).err(), Some(0));
        assert_eq!(*held.lock().unwrap(), 0);

        // Two files that fit only one at a time: the second is told what the
        // first has still to write, and waits.
        let mut first = Held::take(&held, 100, 51).expect("fits alone");
        assert_eq!(Held::take(&held, 100, 51).err(), Some(51));

        // What it writes leaves the hold and shows in the disk's room instead,
        // so it is not counted twice.
        first.wrote(31);
        assert_eq!(*held.lock().unwrap(), 20);
        let second = Held::take(&held, 100 - 31, 49).expect("fits beside it");
        drop(first);
        assert_eq!(*held.lock().unwrap(), 49);
        drop(second);
        assert_eq!(*held.lock().unwrap(), 0);
    }

    #[test]
    fn a_size_is_said_as_it_rounds() {
        for (n, said) in [
            (0, "0 B"),
            (999, "999 B"),
            (1_000, "1.0 KB"),
            (9_940_000, "9.9 MB"),
            (9_960_000, "10 MB"),
            (999_499, "999 KB"),
            (999_950, "1.0 MB"),
            (999_600_000, "1.0 GB"),
        ] {
            assert_eq!(bytes(n), said.replace(' ', "\u{a0}"));
        }
    }

    #[test]
    fn a_file_is_lost_only_while_the_run_goes_on() {
        let mut lost = Lost::default();
        lost.add("IMG_0001.HEIC", "timed out".into(), false);
        lost.add("IMG_0002.HEIC", "gone".into(), false);
        lost.add("IMG_0003.HEIC", "stopped".into(), true);

        let trouble = lost.trouble().expect("two were lost");
        assert_eq!(trouble.failed, 2);
        assert_eq!(
            (trouble.name.as_str(), trouble.reason.as_str()),
            ("IMG_0001.HEIC", "timed out")
        );

        let mut stopped = Lost::default();
        stopped.add("a file", "the copy stopped unexpectedly".into(), true);
        assert!(stopped.trouble().is_none());
    }

    /// Learned on real phones; each answer is a different thing to tell the
    /// person, and testing one by hand means refusing Trust on a phone.
    #[test]
    fn a_refusal_to_pair_says_what_to_do() {
        assert!(matches!(need_of(None), Need::Trust));
        assert!(matches!(
            need_of(Some(IdeviceError::PairingDialogResponsePending)),
            Need::Trust
        ));
        assert!(matches!(
            need_of(Some(IdeviceError::UserDeniedPairing)),
            Need::Replug
        ));
        assert!(matches!(
            need_of(Some(IdeviceError::PasswordProtected)),
            Need::Unlock
        ));
        assert!(matches!(
            need_of(Some(IdeviceError::InvalidHostID)),
            Need::Failed { .. }
        ));
    }

    /// A second import into the folder waits for the first to let go.
    #[test]
    fn one_import_at_a_time_writes_into_a_folder() {
        let dir = std::env::temp_dir().join(format!("rollport-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let first = lock_folder(&dir).unwrap();
        assert!(first.is_some());
        assert!(lock_folder(&dir).is_err());

        drop(first);
        assert!(lock_folder(&dir).unwrap().is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_ends_with_its_news_first() {
        let folder = || Some("cannot write the file".to_string());

        for (fatal, full, stopped, end) in [
            (folder(), true, true, "failed"),
            (folder(), false, false, "failed"),
            (None, true, true, "full"),
            (None, false, true, "stopped"),
            (None, false, false, "done"),
        ] {
            let said = match ending(fatal, full, stopped) {
                End::Failed { .. } => "failed",
                End::Full => "full",
                End::Stopped => "stopped",
                End::Done => "done",
                End::Unplugged => "unplugged",
            };
            assert_eq!(said, end);
        }
    }

    #[test]
    fn only_a_file_that_failed_by_itself_is_tried_again() {
        assert!(worth_again(&Err(Failed::File("timed out".into()))));
        assert!(!worth_again(&Err(Failed::Folder("read-only".into()))));
        assert!(!worth_again(&Err(Failed::Full)));
        assert!(!worth_again(&Ok(Copied::Fetched)));
        assert!(!worth_again(&Ok(Copied::Already)));
    }

    #[test]
    fn time_left_waits_then_holds_then_follows_a_real_change() {
        // Nothing in the first seconds, however sure the rate looks.
        assert_eq!(requote(None, Some(100.0), 1.0), None);

        let first = requote(None, Some(100.0), 3.0);
        assert_eq!(first, Some((100.0, 3.0)));

        // Within the five seconds the quote stands, even far off.
        assert_eq!(requote(first, Some(300.0), 7.0), first);

        // Later, a fresh estimate close to the count-down keeps it.
        assert_eq!(requote(first, Some(93.0), 10.0), first);

        // A fresh one well away from it replaces it.
        assert_eq!(requote(first, Some(150.0), 10.0), Some((150.0, 10.0)));

        // A low or unreliable rate must hide the ETA, not count a stale one to zero.
        assert_eq!(requote(first, None, 20.0), None);
        // Once a usable rate returns, it can be quoted immediately.
        assert_eq!(requote(None, Some(80.0), 21.0), Some((80.0, 21.0)));
    }

    fn when(text: &str) -> chrono::NaiveDateTime {
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    /// Two workers, one rendered name, no filesystem to look at by hand.
    #[test]
    fn one_name_cannot_be_claimed_twice() {
        let dir = std::env::temp_dir().join(format!("rollport-claim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let wanted = dir.join("IMG_0001.HEIC");

        assert_eq!(claim(wanted.clone()).unwrap().0, wanted);
        assert_eq!(
            claim(wanted.clone()).unwrap().0,
            dir.join("IMG_0001_1.HEIC")
        );
        assert_eq!(claim(wanted).unwrap().0, dir.join("IMG_0001_2.HEIC"));

        let _ = fs::remove_dir_all(&dir);
    }

    /// A name with no extension, or with dots in its stem, gets its number
    /// before the last dot only.
    #[test]
    fn a_second_name_keeps_its_dots_and_its_lack_of_extension() {
        let dir = std::env::temp_dir().join(format!("rollport-dots-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        for (wanted, second) in [("IMG", "IMG_1"), ("a.b.HEIC", "a.b_1.HEIC")] {
            claim(dir.join(wanted)).unwrap();
            assert_eq!(claim(dir.join(wanted)).unwrap().0, dir.join(second));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    /// A refusal is answered on the phone only after a replug: asking again
    /// would put a new Trust prompt on it every few seconds.
    #[test]
    fn a_phone_that_refused_trust_is_not_asked_again() {
        let waiting = |need| Device::Waiting {
            udid: "a".into(),
            need,
        };
        assert!(!asks_again(&waiting(Need::Replug)));
        assert!(asks_again(&waiting(Need::Trust)));
        assert!(asks_again(&waiting(Need::Unlock)));
        assert!(asks_again(&waiting(Need::Failed {
            reason: "lockdown".into()
        })));
        assert!(!asks_again(&Device::Ready {
            udid: "a".into(),
            name: "iPhone".into(),
            version: "26.1".into(),
        }));
    }

    #[test]
    fn the_video_half_of_a_live_photo_is_marked() {
        let file = |path: &str| Media {
            path: path.into(),
            size: 1,
            mtime: when("2026-09-02 15:04:11"),
            still: None,
            classification: MediaClassification::default(),
            metadata: MediaMetadata::default(),
        };

        let mut media = vec![
            file("/DCIM/100APPLE/IMG_0001.HEIC"),
            file("/DCIM/100APPLE/IMG_0001.MOV"),
            file("/DCIM/100APPLE/IMG_0002.MOV"),
            file("/DCIM/101APPLE/IMG_0001.MOV"),
            // A ProRAW Live Photo.
            file("/DCIM/102APPLE/IMG_0003.DNG"),
            file("/DCIM/102APPLE/IMG_0003.MOV"),
        ];

        mark_live_videos(&mut media);

        let marked: Vec<bool> = media.iter().map(|file| file.is_live_video()).collect();
        // Only the .mov sharing a name with an image in its own folder.
        assert_eq!(marked, vec![false, true, false, false, false, true]);
    }

    /// The clip is written a second or more after its still. Named with its
    /// own time, the pair would get two names, and other apps would show a
    /// photo and a separate video.
    #[test]
    fn a_live_photo_clip_is_named_and_dated_with_its_still() {
        let file = |path: &str, at: &str| Media {
            path: path.into(),
            size: 1,
            mtime: when(at),
            still: None,
            classification: MediaClassification::default(),
            metadata: MediaMetadata::default(),
        };

        let mut media = vec![
            file("/DCIM/100APPLE/IMG_0001.HEIC", "2026-09-02 23:59:59"),
            file("/DCIM/100APPLE/IMG_0001.MOV", "2026-09-03 00:00:02"),
            file("/DCIM/100APPLE/IMG_0002.MOV", "2026-09-03 00:00:02"),
        ];

        mark_live_videos(&mut media);

        let layout = "{mtime:%Y-%m-%d_%H-%M-%S}_{name}";
        let names: Vec<String> = media
            .iter()
            .map(|file| crate::state::render(layout, name_of(&file.path), file.taken()))
            .collect();
        assert_eq!(
            names,
            [
                "2026-09-02_23-59-59_IMG_0001.HEIC",
                "2026-09-02_23-59-59_IMG_0001.MOV",
                // A film keeps its own time.
                "2026-09-03_00-00-02_IMG_0002.MOV",
            ]
        );

        // Its own time is still what says whether the file is on disk.
        assert_eq!(media[1].mtime, when("2026-09-03 00:00:02"));
    }

    /// A killed run's leftovers go. A copy another window is still writing
    /// stays, and so does a download of somebody else's.
    #[test]
    fn the_sweep_takes_only_our_abandoned_scratch_files() {
        let dir = std::env::temp_dir().join(format!("rollport-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let make = |name: &str, age: Duration| {
            let file = fs::File::create(dir.join(name)).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        };

        let dead = scratch_name("/DCIM/100APPLE/IMG_0001.HEIC");
        let live = scratch_name("/DCIM/100APPLE/IMG_0002.HEIC");
        make(&dead, Duration::from_secs(3600));
        make(&live, Duration::from_secs(5));
        make(".film.mp4.part", Duration::from_secs(3600));

        sweep(&dir);

        assert!(!dir.join(&dead).exists());
        assert!(dir.join(&live).exists());
        assert!(dir.join(".film.mp4.part").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
