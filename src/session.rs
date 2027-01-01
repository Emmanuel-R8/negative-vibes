//! What the person was looking at, kept across restarts: per roll in the
//! roll's folder, and for the window in a file beside the preferences. A
//! missing or damaged file gives defaults, never an error: losing this
//! state costs a click, not a roll.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

/// The file in a roll's folder.
const ROLL_FILE: &str = "session.json";
/// Largest zoom that is kept; a saved value above it is treated as "fit".
const MAX_ZOOM: f64 = 32.0;

/// One roll's view state. Frames are named by `Frame.id`, which survives
/// deletions; a frame index may be reused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RollSession {
    pub selected: Vec<String>,
    pub focused: Option<String>,
    pub preview_view: Vec<String>,
    /// Frames shown as scanned (the left sidebar picture, uncorrected).
    pub as_scanned: Vec<String>,
    /// Frames whose suggestion the person closed.
    pub suggest_closed: Vec<String>,
    /// "roll" or "frame".
    pub scope: String,
    /// `None` means fit to the window.
    pub zoom: Option<f64>,
    /// View centre as fractions of the picture.
    pub centre: Option<[f64; 2]>,
    /// Inspector page key: "conversion", "tone", "detail" or "scan".
    pub page: String,
    pub curve_channel: u8,
    pub wheel_region: usize,
    /// The points clicked for Fit Colour Curve…, kept until the person removes them.
    pub film_points: Vec<FilmPoint>,
}

/// One point for the film colour fit: the frame it is on (by id), its kind
/// (0 is a grey, 1 to 3 the same object seen in several slides), and its place
/// as fractions of the raw scan, before orientation, so turning the frame does
/// not move it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilmPoint {
    pub frame: String,
    pub kind: u8,
    pub x: f64,
    pub y: f64,
}

/// The window's state for the next launch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSession {
    pub last_roll: Option<PathBuf>,
    /// Its `Roll.id`, to find it again when its folder was renamed.
    pub last_roll_id: Option<String>,
    /// Zero when unknown.
    pub width: i32,
    pub height: i32,
    pub maximised: bool,
    /// `None` keeps the application's default.
    pub frames_shown: Option<bool>,
    pub inspector_shown: Option<bool>,
}

/// Keep a zoom only if it is a usable factor; anything else means "fit".
pub fn clamp_zoom(zoom: Option<f64>) -> Option<f64> {
    zoom.filter(|z| z.is_finite() && *z > 0.0 && *z <= MAX_ZOOM)
}

/// Keep a view centre only if both fractions lie on the picture.
pub fn clamp_centre(centre: Option<[f64; 2]>) -> Option<[f64; 2]> {
    centre.filter(|c| c.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
}

/// The roll's session file, in the roll's folder.
pub fn roll_path(root: &Path) -> PathBuf {
    root.join(ROLL_FILE)
}

/// The window's session file, beside the preferences.
pub fn window_path() -> PathBuf {
    crate::prefs::path().with_file_name("window.json")
}

pub fn load_roll(root: &Path) -> RollSession {
    let mut session: RollSession = load_from(&roll_path(root));
    session.zoom = clamp_zoom(session.zoom);
    session.centre = clamp_centre(session.centre);
    session
}

pub fn save_roll(root: &Path, session: &RollSession) -> std::io::Result<()> {
    save_to(&roll_path(root), session)
}

pub fn load_window() -> WindowSession {
    load_from(&window_path())
}

pub fn save_window(session: &WindowSession) -> std::io::Result<()> {
    save_to(&window_path(), session)
}

fn load_from<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Write to a temporary file beside the target, then rename it over the target,
/// so a crash leaves either the old file or the new one.
fn save_to<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nv-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn roll_session_round_trips() {
        let dir = temp_dir("round-trip");
        let session = RollSession {
            selected: vec!["a".into(), "c".into()],
            focused: Some("c".into()),
            preview_view: vec!["c".into()],
            as_scanned: vec!["a".into()],
            suggest_closed: vec!["b".into()],
            scope: "frame".into(),
            zoom: Some(2.0),
            centre: Some([0.25, 0.75]),
            page: "tone".into(),
            curve_channel: 2,
            wheel_region: 3,
            film_points: vec![FilmPoint { frame: "c".into(), kind: 2, x: 0.25, y: 0.5 }, FilmPoint { frame: "a".into(), kind: 0, x: 0.9, y: 0.1 }],
        };
        save_roll(&dir, &session).expect("save");
        assert_eq!(load_roll(&dir), session);
        assert!(!roll_path(&dir).with_file_name("session.json.tmp").exists());
    }

    #[test]
    fn roll_session_without_film_points_reads_as_none() {
        let dir = temp_dir("no-film-points");
        std::fs::write(roll_path(&dir), r#"{"selected":["a"],"zoom":2.0}"#).expect("write");
        let loaded = load_roll(&dir);
        assert_eq!(loaded.zoom, Some(2.0));
        assert!(loaded.film_points.is_empty());
    }

    #[test]
    fn a_film_point_without_a_field_takes_the_default() {
        let dir = temp_dir("partial-point");
        std::fs::write(roll_path(&dir), r#"{"film_points":[{"frame":"a","x":0.5,"y":0.25}]}"#).expect("write");
        let loaded = load_roll(&dir);
        assert_eq!(loaded.film_points, vec![FilmPoint { frame: "a".into(), kind: 0, x: 0.5, y: 0.25 }]);
    }

    #[test]
    fn roll_session_without_as_scanned_reads_as_none() {
        let dir = temp_dir("old-file");
        std::fs::write(roll_path(&dir), r#"{"selected":["a"],"preview_view":["a"]}"#).expect("write");
        let loaded = load_roll(&dir);
        assert_eq!(loaded.selected, vec!["a".to_string()]);
        assert!(loaded.as_scanned.is_empty());
    }

    #[test]
    fn window_session_round_trips() {
        let path = temp_dir("window").join("window.json");
        let session = WindowSession {
            last_roll: Some("/x/roll".into()),
            last_roll_id: Some("id".into()),
            width: 1200,
            height: 800,
            maximised: true,
            frames_shown: Some(false),
            inspector_shown: Some(true),
        };
        save_to(&path, &session).expect("save");
        assert_eq!(load_from::<WindowSession>(&path), session);
    }

    #[test]
    fn missing_and_unknown_fields_take_defaults() {
        let dir = temp_dir("fields");
        assert_eq!(load_roll(&dir), RollSession::default());
        std::fs::write(roll_path(&dir), r#"{"scope":"frame","from_a_newer_version":{"x":1},"zoom":4.0}"#).expect("write");
        let session = load_roll(&dir);
        assert_eq!(session.scope, "frame");
        assert_eq!(session.zoom, Some(4.0));
        assert!(session.selected.is_empty());
        assert_eq!(session.focused, None);
        assert_eq!(session.page, "");
    }

    #[test]
    fn damaged_file_gives_defaults() {
        let dir = temp_dir("damaged");
        std::fs::write(roll_path(&dir), b"{\"selected\": [\"a\"").expect("write");
        assert_eq!(load_roll(&dir), RollSession::default());
        std::fs::write(roll_path(&dir), b"[1,2,3]").expect("write");
        assert_eq!(load_roll(&dir), RollSession::default());
    }

    #[test]
    fn bad_zoom_and_centre_are_dropped() {
        for bad in [f64::NAN, f64::INFINITY, 0.0, -1.0, 32.5] {
            assert_eq!(clamp_zoom(Some(bad)), None, "zoom {bad}");
        }
        assert_eq!(clamp_zoom(None), None);
        assert_eq!(clamp_zoom(Some(2.0)), Some(2.0));
        assert_eq!(clamp_zoom(Some(32.0)), Some(32.0));

        let dir = temp_dir("bad-zoom");
        std::fs::write(roll_path(&dir), r#"{"zoom":-3.0,"centre":[1.5,0.5]}"#).expect("write");
        let session = load_roll(&dir);
        assert_eq!(session.zoom, None);
        assert_eq!(session.centre, None);
    }
}
