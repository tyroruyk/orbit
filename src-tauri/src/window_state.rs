use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, Size, WebviewWindow};

const MIN_WINDOW_WIDTH: u32 = 480;
const MIN_WINDOW_HEIGHT: u32 = 360;
const MAX_WINDOW_DIMENSION: u32 = 8_192;
const SAVE_DEBOUNCE_MS: u64 = 350;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindowState {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
}

impl SavedWindowState {
    fn sanitized(mut self) -> Option<Self> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        self.width = self.width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_DIMENSION);
        self.height = self.height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_DIMENSION);
        Some(self)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub fn is_position_visible_on_monitors(
    x: i32,
    y: i32,
    window_width_px: u32,
    monitors: &[MonitorRect],
) -> bool {
    if monitors.is_empty() {
        return true;
    }
    let win_right = i64::from(x) + i64::from(window_width_px.max(120));
    let win_title_bottom = i64::from(y) + 48;

    monitors.iter().any(|mon| {
        let mon_left = i64::from(mon.x);
        let mon_top = i64::from(mon.y);
        let mon_right = mon_left + i64::from(mon.width);
        let mon_bottom = mon_top + i64::from(mon.height);

        let overlap_x = (win_right.min(mon_right) - i64::from(x).max(mon_left)).max(0);
        let overlap_y = (win_title_bottom.min(mon_bottom) - i64::from(y).max(mon_top)).max(0);
        overlap_x >= 80 && overlap_y >= 20
    })
}

pub struct WindowStateStore {
    file_path: PathBuf,
    current: Mutex<Option<SavedWindowState>>,
    restored: AtomicBool,
    save_seq: AtomicU64,
}

impl WindowStateStore {
    pub fn new(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_config_dir()
            .or_else(|_| app.path().app_data_dir())
            .unwrap_or_else(|_| std::env::temp_dir());
        Self {
            file_path: dir.join("window-state.json"),
            current: Mutex::new(None),
            restored: AtomicBool::new(false),
            save_seq: AtomicU64::new(0),
        }
    }

    pub fn restore(&self, window: &WebviewWindow) {
        let loaded = load_state_from_disk(&self.file_path);
        if let Some(saved) = loaded {
            if let Ok(mut guard) = self.current.lock() {
                *guard = Some(saved.clone());
            }

            let _ = window.set_size(Size::Logical(LogicalSize::new(
                f64::from(saved.width),
                f64::from(saved.height),
            )));

            if let (Some(x), Some(y)) = (saved.x, saved.y) {
                let scale = window.scale_factor().unwrap_or(1.0);
                let approx_phys_width = (f64::from(saved.width) * scale).round() as u32;
                let monitors: Vec<MonitorRect> = window
                    .available_monitors()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mon| {
                        let pos = mon.position();
                        let size = mon.size();
                        MonitorRect {
                            x: pos.x,
                            y: pos.y,
                            width: size.width,
                            height: size.height,
                        }
                    })
                    .collect();

                if is_position_visible_on_monitors(x, y, approx_phys_width, &monitors) {
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                }
            }

            if saved.maximized {
                let _ = window.maximize();
            }
        }

        self.restored.store(true, Ordering::SeqCst);
        self.capture_from_window(window);
    }

    pub fn capture_from_window(&self, window: &WebviewWindow) {
        if !self.restored.load(Ordering::SeqCst) {
            return;
        }
        if window.is_minimized().unwrap_or(false) {
            return;
        }
        let maximized = window.is_maximized().unwrap_or(false);

        let Ok(mut guard) = self.current.lock() else {
            return;
        };

        if maximized {
            if let Some(existing) = guard.as_mut() {
                existing.maximized = true;
            } else if let Some(snapshot) = read_window_geometry(window, true) {
                *guard = Some(snapshot);
            }
            return;
        }

        if let Some(snapshot) = read_window_geometry(window, false) {
            *guard = Some(snapshot);
        }
    }

    pub fn schedule_debounced_save(&self, app: &AppHandle) {
        if !self.restored.load(Ordering::SeqCst) {
            return;
        }
        let seq = self.save_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio_sleep(Duration::from_millis(SAVE_DEBOUNCE_MS)).await;
            let store = app_handle.state::<WindowStateStore>();
            if store.save_seq.load(Ordering::SeqCst) == seq {
                store.flush_to_disk();
            }
        });
    }

    pub fn flush_to_disk(&self) {
        if !self.restored.load(Ordering::SeqCst) {
            return;
        }
        let snapshot = match self.current.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        if let Some(state) = snapshot {
            let _ = save_state_to_disk(&self.file_path, &state);
        }
    }
}

async fn tokio_sleep(duration: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(duration);
    })
    .await;
}

fn read_window_geometry(window: &WebviewWindow, maximized: bool) -> Option<SavedWindowState> {
    let scale = window.scale_factor().unwrap_or(1.0);
    let inner = window.inner_size().ok()?;
    let logical = inner.to_logical::<f64>(scale);
    let width = logical.width.round() as u32;
    let height = logical.height.round() as u32;
    let outer_pos = window.outer_position().ok();

    SavedWindowState {
        width,
        height,
        x: outer_pos.map(|p| p.x),
        y: outer_pos.map(|p| p.y),
        maximized,
    }
    .sanitized()
}

fn load_state_from_disk(path: &Path) -> Option<SavedWindowState> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: SavedWindowState = serde_json::from_str(&raw).ok()?;
    parsed.sanitized()
}

fn save_state_to_disk(path: &Path, state: &SavedWindowState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let json = serde_json::to_string_pretty(state).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|error| error.to_string())?;
    fs::rename(&tmp, path).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_sanitized_window_state() {
        let dir = std::env::temp_dir().join("orbit-window-state-test");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("window-state.json");

        let state = SavedWindowState {
            width: 1280,
            height: 840,
            x: Some(120),
            y: Some(80),
            maximized: false,
        };
        save_state_to_disk(&path, &state).unwrap();

        let loaded = load_state_from_disk(&path).unwrap();
        assert_eq!(loaded, state);

        let tiny = SavedWindowState {
            width: 100,
            height: 90,
            x: None,
            y: None,
            maximized: true,
        };
        save_state_to_disk(&path, &tiny).unwrap();
        let clamped = load_state_from_disk(&path).unwrap();
        assert_eq!(clamped.width, MIN_WINDOW_WIDTH);
        assert_eq!(clamped.height, MIN_WINDOW_HEIGHT);
        assert!(clamped.maximized);
    }

    #[test]
    fn validates_position_against_connected_monitors() {
        let monitors = vec![MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert!(is_position_visible_on_monitors(100, 100, 900, &monitors));
        assert!(!is_position_visible_on_monitors(2500, 100, 900, &monitors));
        assert!(!is_position_visible_on_monitors(-1000, 100, 900, &monitors));
        assert!(!is_position_visible_on_monitors(100, 1100, 900, &monitors));
    }
}
