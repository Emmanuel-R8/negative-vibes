use crate::{Result, model::Roll};
use std::path::{Path, PathBuf};

const ROLL_JSON: &str = "roll.json";
const EXPORTS_JSON: &str = "exports.json";
/// What the folder holds and how its pictures are made, for whoever opens it without the app.
const GUIDE: &str = "AGENT.md";

/// One finished export.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportRecord {
    pub frame: u32,
    /// The file written. In `exports.json` a file inside the roll is named from the roll's folder,
    /// so that the folder can be renamed; [`RollStore::exports`] gives full paths.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// ISO 8601, UTC.
    pub at: String,
    pub settings: nv_export::ExportSettings,
    /// The frame's own id, as its number may come to mean another picture. Empty in records
    /// written before this was kept.
    #[serde(default)]
    pub frame_id: String,
}

/// The file an earlier export of this frame left at `dir/stem.ext`, or at the `stem (2).ext` it
/// got instead: the one a new export may write over. `None` when there is none, or when the last
/// thing written there was another frame.
pub fn previous_export(records: &[ExportRecord], frame: u32, frame_id: &str, dir: &Path, stem: &str, ext: &str) -> Option<PathBuf> {
    let plain = dir.join(format!("{stem}.{ext}"));
    let same_name = |p: &Path| {
        let numbered = || {
            let n = p.file_name()?.to_str()?.strip_prefix(stem)?.strip_prefix(" (")?.strip_suffix(&format!(").{ext}"))?;
            n.parse::<u32>().ok()
        };
        p == plain || (p.parent() == Some(dir) && numbered().is_some())
    };
    let ours = |p: &Path| {
        let last = records.iter().rev().find(|r| Path::new(&r.file) == p);
        last.is_some_and(|r| if r.frame_id.is_empty() { r.frame == frame } else { r.frame_id == frame_id }) && p.is_file()
    };
    if ours(&plain) {
        return Some(plain);
    }
    records.iter().rev().map(|r| PathBuf::from(&r.file)).find(|p| same_name(p) && ours(p))
}

/// What `path` is called from the roll's folder, when it is inside it: also when it was written
/// down in full before the folder was renamed, and the same thing is found under the new name.
pub fn inside_roll(root: &Path, path: &Path) -> Option<PathBuf> {
    if path.is_relative() {
        return Some(path.to_owned());
    }
    if let Ok(rest) = path.strip_prefix(root) {
        return Some(rest.to_owned());
    }
    if path.exists() {
        return None;
    }
    let mut parts = path.components();
    parts.by_ref().find(|c| Path::new(c.as_os_str()).extension().is_some_and(|e| e == "nvroll"))?;
    let rest = parts.as_path().to_owned();
    (!rest.as_os_str().is_empty() && root.join(&rest).exists()).then_some(rest)
}

/// The roll with this id among the folders in `library`, for one that was renamed there. Of
/// several copies, the one saved last.
pub fn find_roll(library: &Path, id: &str) -> Option<PathBuf> {
    let saved = |root: &Path| std::fs::metadata(root.join(ROLL_JSON)).and_then(|m| m.modified()).ok();
    let rolls = std::fs::read_dir(library).ok()?.flatten().map(|e| e.path());
    rolls.filter(|p| saved(p).is_some() && RollStore::open(p).is_ok_and(|s| s.roll.id == id)).max_by_key(|p| saved(p))
}

/// Manages a roll folder on disk.
pub struct RollStore {
    root: PathBuf,
    pub roll: Roll,
}

impl RollStore {
    /// Create a new roll folder at `parent/<name>.nvroll/`.
    pub fn create(parent: &Path, name: &str) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "Empty roll name").into());
        }
        let dir_name = sanitise(name);
        std::fs::create_dir_all(parent)?;
        // Claim the directory atomically. Two imports in the same second, or two
        // names with the same sanitised spelling, must never share roll.json.
        let mut suffix = 1u32;
        let root = loop {
            let path = if suffix == 1 { parent.join(format!("{dir_name}.nvroll")) } else { parent.join(format!("{dir_name}_{suffix}.nvroll")) };
            match std::fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => suffix += 1,
                Err(e) => return Err(e.into()),
            }
        };
        std::fs::create_dir_all(root.join("raw"))?;
        std::fs::create_dir_all(root.join("thumbs"))?;
        std::fs::write(root.join(GUIDE), include_str!("agent.md"))?;

        let store = Self { root, roll: Roll::new(name) };
        store.save()?;
        Ok(store)
    }

    /// Open an existing roll folder.
    pub fn open(root: &Path) -> Result<Self> {
        let json_path = root.join(ROLL_JSON);
        let json = std::fs::read_to_string(&json_path)?;
        let roll: Roll = serde_json::from_str(&json)?;
        Ok(Self { root: root.to_owned(), roll })
    }

    /// Wrap a roll that is already in memory with the folder it lives in.
    pub fn from_parts(root: PathBuf, roll: Roll) -> Self {
        Self { root, roll }
    }

    /// Atomically write `roll.json`.
    pub fn save(&self) -> Result<()> {
        let json = serde_json::to_string_pretty(&self.roll)?;
        let tmp = self.root.join(".roll.json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, self.root.join(ROLL_JSON))?;
        Ok(())
    }

    /// Add an entry to `exports.json`: what was exported where, so a roll
    /// remembers its output. The file is a JSON array, replaced atomically.
    pub fn record_export(&self, record: &ExportRecord) -> Result<()> {
        let path = self.root.join(EXPORTS_JSON);
        let mut all: Vec<ExportRecord> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut record = record.clone();
        if let Ok(inside) = Path::new(&record.file).strip_prefix(&self.root) {
            record.file = inside.to_string_lossy().into_owned();
        }
        all.push(record);
        let tmp = self.root.join(".exports.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&all)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Everything exported so far, oldest first.
    pub fn exports(&self) -> Vec<ExportRecord> {
        let mut all: Vec<ExportRecord> = std::fs::read(self.root.join(EXPORTS_JSON)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for r in &mut all {
            let written = Path::new(&r.file);
            let Some(here) = inside_roll(&self.root, written).map(|rest| self.root.join(rest)) else { continue };
            // A full path from before a rename is only taken for the file of that name here when
            // it is as long as the one that was written.
            if written.is_relative() || written == here || std::fs::metadata(&here).is_ok_and(|m| m.len() == r.bytes) {
                r.file = here.to_string_lossy().into_owned();
            }
        }
        all
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn raw_dir(&self) -> PathBuf {
        self.root.join("raw")
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        self.root.join("thumbs")
    }

    /// Path to a raw file by name.
    pub fn raw_path(&self, filename: &str) -> PathBuf {
        self.raw_dir().join(filename)
    }

    /// Path to a preview scan for a frame.
    pub fn preview_path(&self, frame_index: u32) -> PathBuf {
        self.raw_dir().join(format!("frame-{frame_index:02}.prev.tif"))
    }

    /// Path to the full raw scan for a frame.
    pub fn scan_path(&self, frame_index: u32) -> PathBuf {
        self.raw_dir().join(format!("frame-{frame_index:02}.tif"))
    }

    /// Path to a thumbnail for a frame.
    pub fn thumb_path(&self, frame_index: u32) -> PathBuf {
        self.thumbs_dir().join(format!("frame-{frame_index:02}.jpg"))
    }
}

fn sanitise(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect::<String>().replace(' ', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rolls_never_replace_old_ones() {
        let dir = std::env::temp_dir().join(format!("nv-store-distinct-{}", std::process::id()));
        let mut first = RollStore::create(&dir, "Estiu 2026").unwrap();
        first.roll.add_frame();
        first.roll.frame_mut(1).unwrap().label = Some("Platja".into());
        first.save().unwrap();
        let second = RollStore::create(&dir, "Estiu 2026").unwrap();
        let third = RollStore::create(&dir, "Estiu/2026").unwrap();
        assert_ne!(first.root(), second.root());
        assert_ne!(second.root(), third.root());
        assert_ne!(first.roll.id, second.roll.id);
        assert!(second.roll.frames.is_empty());
        assert_eq!(RollStore::open(first.root()).unwrap().roll.frames[0].label.as_deref(), Some("Platja"));
        assert!(RollStore::create(&dir, " ").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_roll_folder_can_be_renamed() {
        let dir = std::env::temp_dir().join(format!("nv-store-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = RollStore::create(&dir, "r").unwrap();
        let old = store.root().to_owned();
        std::fs::create_dir(old.join("exported")).unwrap();
        for (name, text) in [("1.png", "one"), ("2.png", "two"), ("3.png", "another")] {
            std::fs::write(old.join("exported").join(name), text).unwrap();
        }
        let rec = |frame, file: PathBuf| ExportRecord {
            frame,
            file: file.to_string_lossy().into_owned(),
            width: 1,
            height: 1,
            bytes: 3,
            at: String::new(),
            settings: Default::default(),
            frame_id: String::new(),
        };
        store.record_export(&rec(1, old.join("exported/1.png"))).unwrap();
        let text = std::fs::read_to_string(old.join(EXPORTS_JSON)).unwrap();
        assert!(text.contains("\"exported/1.png\"") && !text.contains("r.nvroll"), "{text}");
        // Older versions wrote the full path.
        let mut all: Vec<ExportRecord> = serde_json::from_str(&text).unwrap();
        all.extend([rec(2, old.join("exported/2.png")), rec(3, old.join("exported/3.png"))]);
        std::fs::write(old.join(EXPORTS_JSON), serde_json::to_vec(&all).unwrap()).unwrap();

        let new = dir.join("A new name");
        std::fs::rename(&old, &new).unwrap();
        let back = RollStore::open(&new).unwrap();
        let exported = new.join("exported");
        let found = |n: u32| previous_export(&back.exports(), n, "", &exported, &n.to_string(), "png");
        assert_eq!((found(1), found(2)), (Some(exported.join("1.png")), Some(exported.join("2.png"))));
        assert_eq!(found(3), None, "not the length that was written: not ours to replace");
        assert_eq!(inside_roll(&new, &old.join("exported")), Some("exported".into()));
        assert_eq!(inside_roll(&new, &old.join("nowhere")), None);
        assert_eq!(inside_roll(&new, Path::new("/")), None, "a folder elsewhere stays as it is");

        assert_eq!(find_roll(&dir, &back.roll.id), Some(new.clone()));
        assert_eq!(find_roll(&dir, "no such id"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The guide in every roll names every field a person can meet in its files.
    #[test]
    fn the_guide_explains_every_field() {
        let dir = std::env::temp_dir().join(format!("nv-store-guide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = RollStore::create(&dir, "r").unwrap();
        let guide = std::fs::read_to_string(store.root().join("AGENT.md")).unwrap();
        store.roll.add_frame();
        store.roll.frames[0].preview_dpi = Some(1);
        store.roll.frames[0].raw = Some(crate::RawRef {
            filename: String::new(),
            scan: crate::model::ScanSettings { scanner: String::new(), resolution_dpi: 1, depth: 16, channels: 4, scanned_at: String::new() },
            has_ir: true,
            width_px: 1,
            height_px: 1,
            black: Some(3.0),
        });
        let record = ExportRecord { frame: 1, file: String::new(), width: 1, height: 1, bytes: 1, at: String::new(), settings: Default::default(), frame_id: String::new() };
        fn names(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(m) => m.iter().for_each(|(k, v)| {
                    out.push(k.clone());
                    names(v, out);
                }),
                serde_json::Value::Array(a) => a.iter().for_each(|v| names(v, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        names(&serde_json::to_value(&store.roll).unwrap(), &mut all);
        names(&serde_json::to_value(&record).unwrap(), &mut all);
        names(&serde_json::to_value(nv_process::film_colour::FilmCurve::none()).unwrap(), &mut all);
        all.retain(|k| !guide.contains(&format!("`{k}`")));
        all.sort();
        all.dedup();
        assert!(all.is_empty(), "not in agent.md: {all:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_this_frames_own_export_may_be_replaced() {
        let dir = std::env::temp_dir().join(format!("nv-store-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rec = |frame, id: &str, name: &str| ExportRecord {
            frame,
            file: dir.join(name).to_string_lossy().into_owned(),
            width: 1,
            height: 1,
            bytes: 1,
            at: String::new(),
            settings: Default::default(),
            frame_id: id.into(),
        };
        for name in ["22.png", "22 (2).png", "3.png", "4.png", "5.png", "6.png", "6 (2).png", "6 (old).png"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let all = [
            rec(22, "", "22.png"),
            rec(22, "", "22 (2).png"),
            rec(4, "deleted", "4.png"),
            rec(5, "a", "5.png"),
            rec(8, "b", "5.png"),
            rec(7, "c", "6.png"),
            rec(6, "d", "6 (2).png"),
            rec(9, "e", "gone.png"),
            rec(6, "d", "6 (old).png"),
        ];
        let found = |frame, id: &str, stem: &str| previous_export(&all, frame, id, &dir, stem, "png").map(|p| p.file_name().unwrap().to_str().unwrap().to_owned());
        assert_eq!(found(22, "x", "22").as_deref(), Some("22.png"), "an old record goes by the number");
        assert_eq!(found(3, "x", "3"), None, "a file we did not write");
        assert_eq!(found(4, "new", "4"), None, "the number was given to another picture");
        assert_eq!(found(5, "a", "5"), None, "another frame was written there since");
        assert_eq!(found(6, "d", "6").as_deref(), Some("6 (2).png"), "the numbered one is ours");
        assert_eq!(found(9, "e", "gone"), None, "nothing to replace");
        assert_eq!(previous_export(&all, 22, "x", &dir, "22", "tif"), None, "another format");
        assert_eq!(previous_export(&all, 22, "x", &dir.join("other"), "22", "png"), None, "another folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exports_are_remembered_in_order() {
        let dir = std::env::temp_dir().join(format!("nv-store-exports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = RollStore::create(&dir, "r").unwrap();
        assert!(store.exports().is_empty());
        let rec = |frame, file: &str| ExportRecord {
            frame,
            file: file.into(),
            width: 10,
            height: 5,
            bytes: 99,
            at: "2026-10-08T12:00:00Z".into(),
            settings: nv_export::ExportSettings::default(),
            frame_id: "f".into(),
        };
        store.record_export(&rec(1, "/out/a.tif")).unwrap();
        store.record_export(&rec(2, "/out/b.tif")).unwrap();
        let back = RollStore::open(store.root()).unwrap().exports();
        assert_eq!(back.iter().map(|r| r.file.as_str()).collect::<Vec<_>>(), ["/out/a.tif", "/out/b.tif"]);
        assert_eq!(back[1], rec(2, "/out/b.tif"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
