use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use egui::{Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2};

use crate::core::hero_select::{CopyReport, DatasetStats, FilterCriteria, FilteredPhoto, HeroSelectEngine};
use crate::core::indexer::{PhotoIndexer, ScanReport};
use crate::core::quick_timelapse::{render_timelapse, TimelapseConfig, TimelapseReport};
use crate::core::sequence_builder::{build_sequence, SequenceMode, SequencePhase, SequenceReport};
use crate::core::time_stamper::{stamp_directory, StampReport, WatermarkConfig, WatermarkPosition};
use crate::error::{AppError, Result};
use crate::ui::i18n::{t, Language, TextKey};

const EMBEDDED_ICON_BYTES: &[u8] = include_bytes!("../../assets/herolapse.ico");
const HERO_PAGE_SIZE: usize = 50;
const HERO_GRID_COLS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    #[default]
    HeroSelect,
    TimeStamper,
    SequenceBuilder,
    QuickTimelapse,
}

pub fn load_embedded_app_icon() -> Result<egui::IconData> {
    let img = image::load_from_memory(EMBEDDED_ICON_BYTES)
        .map_err(|e| AppError::InvalidInput(format!("failed to decode embedded icon: {e}")))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Ok(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

pub fn drag_delta_to_normalized(
    current_x_pct: f32,
    current_y_pct: f32,
    delta_x_px: f32,
    delta_y_px: f32,
    preview_w: f32,
    preview_h: f32,
) -> (f32, f32) {
    let base_x = if current_x_pct.is_finite() {
        current_x_pct.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let base_y = if current_y_pct.is_finite() {
        current_y_pct.clamp(0.0, 1.0)
    } else {
        0.0
    };

    if !preview_w.is_finite() || !preview_h.is_finite() || preview_w <= 0.0 || preview_h <= 0.0 {
        return (base_x, base_y);
    }

    let dx = if delta_x_px.is_finite() {
        delta_x_px / preview_w
    } else {
        0.0
    };
    let dy = if delta_y_px.is_finite() {
        delta_y_px / preview_h
    } else {
        0.0
    };

    ((base_x + dx).clamp(0.0, 1.0), (base_y + dy).clamp(0.0, 1.0))
}

enum HeroWorkerMsg {
    ScanProgress(usize, usize),
    ScanDone {
        report: ScanReport,
        stats: DatasetStats,
    },
    CopyProgress(usize, usize),
    CopyDone(CopyReport),
    Error(String),
}

enum StampWorkerMsg {
    Progress(usize, usize, String),
    Done(StampReport),
    Error(String),
}

enum SeqWorkerMsg {
    Progress(SequencePhase, usize, usize),
    Done(SequenceReport),
    Error(String),
}

enum VideoWorkerMsg {
    Progress(usize, usize),
    Done(TimelapseReport),
    Error(String),
}

struct HeroSelectTabState {
    source_dir: Option<PathBuf>,
    dest_dir: Option<PathBuf>,
    start_date: String,
    end_date: String,
    start_time: String,
    end_time: String,
    days_enabled: [bool; 7],
    min_ev: String,
    max_ev: String,
    detected_ev: Option<(f64, f64)>,
    exclude_blur: bool,
    sharpness_threshold: String,
    sharpness_stats: (f64, f64),
    current_page: usize,
    page_size: usize,
    total_filtered: usize,
    total_indexed: usize,
    page_photos: Vec<FilteredPhoto>,
    page_textures: Vec<Option<TextureHandle>>,
    textures_dirty: bool,
    progress: f32,
    status_text: String,
    error_text: Option<String>,
    busy: bool,
    cancel_flag: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<HeroWorkerMsg>>,
}

impl Default for HeroSelectTabState {
    fn default() -> Self {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        Self {
            source_dir: None,
            dest_dir: None,
            start_date: today.clone(),
            end_date: today,
            start_time: "08:00".to_string(),
            end_time: "18:00".to_string(),
            days_enabled: [true, true, true, true, true, false, false],
            min_ev: "-20.0".to_string(),
            max_ev: "20.0".to_string(),
            detected_ev: None,
            exclude_blur: true,
            sharpness_threshold: "0.0".to_string(),
            sharpness_stats: (0.0, 0.0),
            current_page: 0,
            page_size: HERO_PAGE_SIZE,
            total_filtered: 0,
            total_indexed: 0,
            page_photos: Vec::new(),
            page_textures: Vec::new(),
            textures_dirty: false,
            progress: 0.0,
            status_text: String::new(),
            error_text: None,
            busy: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            rx: None,
        }
    }
}

struct TimeStamperTabState {
    input_dir: Option<PathBuf>,
    output_dir: Option<PathBuf>,
    x_pct: f32,
    y_pct: f32,
    preview_image_bytes: Option<ColorImage>,
    preview_texture: Option<TextureHandle>,
    preview_dirty: bool,
    progress: f32,
    status_text: String,
    error_text: Option<String>,
    busy: bool,
    cancel_flag: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<StampWorkerMsg>>,
}

impl Default for TimeStamperTabState {
    fn default() -> Self {
        Self {
            input_dir: None,
            output_dir: None,
            x_pct: 0.75,
            y_pct: 0.85,
            preview_image_bytes: None,
            preview_texture: None,
            preview_dirty: false,
            progress: 0.0,
            status_text: String::new(),
            error_text: None,
            busy: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            rx: None,
        }
    }
}

struct SequenceBuilderTabState {
    input_dir: Option<PathBuf>,
    output_dir: Option<PathBuf>,
    in_place: bool,
    prefix: String,
    progress: f32,
    status_text: String,
    error_text: Option<String>,
    busy: bool,
    cancel_flag: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<SeqWorkerMsg>>,
}

impl Default for SequenceBuilderTabState {
    fn default() -> Self {
        Self {
            input_dir: None,
            output_dir: None,
            in_place: false,
            prefix: "timelapse".to_string(),
            progress: 0.0,
            status_text: String::new(),
            error_text: None,
            busy: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            rx: None,
        }
    }
}

struct QuickTimelapseTabState {
    source_dir: Option<PathBuf>,
    output_file: Option<PathBuf>,
    duration_secs: String,
    fps: String,
    anti_flicker_fade: bool,
    progress: f32,
    status_text: String,
    error_text: Option<String>,
    busy: bool,
    cancel_flag: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<VideoWorkerMsg>>,
}

impl Default for QuickTimelapseTabState {
    fn default() -> Self {
        Self {
            source_dir: None,
            output_file: None,
            duration_secs: "10".to_string(),
            fps: "30".to_string(),
            anti_flicker_fade: true,
            progress: 0.0,
            status_text: String::new(),
            error_text: None,
            busy: false,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            rx: None,
        }
    }
}

pub struct HerolapseApp {
    language: Language,
    active_tab: ActiveTab,
    hero: HeroSelectTabState,
    stamper: TimeStamperTabState,
    sequence: SequenceBuilderTabState,
    timelapse: QuickTimelapseTabState,
}

impl Default for HerolapseApp {
    fn default() -> Self {
        Self::new_headless()
    }
}

impl HerolapseApp {
    pub fn new_headless() -> Self {
        Self {
            language: Language::En,
            active_tab: ActiveTab::HeroSelect,
            hero: HeroSelectTabState::default(),
            stamper: TimeStamperTabState::default(),
            sequence: SequenceBuilderTabState::default(),
            timelapse: QuickTimelapseTabState::default(),
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        Self::new_headless()
    }

    pub fn set_language(&mut self, lang: Language) {
        self.language = lang;
    }

    pub fn set_active_tab(&mut self, tab: ActiveTab) {
        self.active_tab = tab;
    }

    pub fn is_hero_busy(&self) -> bool {
        self.hero.busy
    }

    pub fn hero_total_filtered(&self) -> usize {
        self.hero.total_filtered
    }

    pub fn hero_page_size(&self) -> usize {
        self.hero.page_size
    }

    pub fn hero_current_page(&self) -> usize {
        self.hero.current_page
    }

    pub fn set_quick_timelapse_duration(&mut self, s: &str) {
        self.timelapse.duration_secs = s.to_string();
    }

    pub fn quick_timelapse_error(&self) -> Option<&str> {
        self.timelapse.error_text.as_deref()
    }

    pub fn is_quick_timelapse_busy(&self) -> bool {
        self.timelapse.busy
    }

    pub fn set_sequence_prefix(&mut self, s: &str) {
        self.sequence.prefix = s.to_string();
    }

    pub fn sequence_error(&self) -> Option<&str> {
        self.sequence.error_text.as_deref()
    }

    pub fn is_sequence_busy(&self) -> bool {
        self.sequence.busy
    }

    pub fn time_stamper_error(&self) -> Option<&str> {
        self.stamper.error_text.as_deref()
    }

    pub fn is_time_stamper_busy(&self) -> bool {
        self.stamper.busy
    }

    pub fn start_hero_scan(&mut self, dir: PathBuf) {
        if self.hero.busy {
            return;
        }
        self.hero.source_dir = Some(dir.clone());
        self.hero.error_text = None;
        self.hero.progress = 0.0;
        self.hero.busy = true;
        self.hero.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.hero.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.hero.rx = Some(rx);

        thread::spawn(move || match PhotoIndexer::new(&dir) {
            Ok(indexer) => {
                let tx_prog = tx.clone();
                match indexer.scan_directory(
                    move |done, total| {
                        let _ = tx_prog.send(HeroWorkerMsg::ScanProgress(done, total));
                    },
                    &cancel,
                ) {
                    Ok(report) => {
                        let stats = HeroSelectEngine::new(&dir)
                            .and_then(|e| e.dataset_stats())
                            .unwrap_or(DatasetStats {
                                ev_range: None,
                                date_range: None,
                                sharpness_mean: 0.0,
                                sharpness_recommended: 0.0,
                            });
                        let _ = tx.send(HeroWorkerMsg::ScanDone { report, stats });
                    }
                    Err(e) => {
                        let _ = tx.send(HeroWorkerMsg::Error(e.to_string()));
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(HeroWorkerMsg::Error(e.to_string()));
            }
        });
    }

    pub fn apply_hero_filters(&mut self) {
        self.hero.current_page = 0;
        self.load_hero_page();
    }

    fn build_hero_criteria(&self) -> Result<FilterCriteria> {
        let allowed_days: Vec<u8> = self
            .hero
            .days_enabled
            .iter()
            .enumerate()
            .filter_map(|(idx, &on)| if on { Some(idx as u8) } else { None })
            .collect();
        let min_ev: f64 = self.hero.min_ev.trim().parse().unwrap_or(-100.0);
        let max_ev: f64 = self.hero.max_ev.trim().parse().unwrap_or(100.0);
        let sharpness_threshold: f64 = self.hero.sharpness_threshold.trim().parse().unwrap_or(0.0);
        Ok(FilterCriteria {
            start_date: self.hero.start_date.trim().to_string(),
            end_date: self.hero.end_date.trim().to_string(),
            start_time: self.hero.start_time.trim().to_string(),
            end_time: self.hero.end_time.trim().to_string(),
            allowed_days,
            min_ev,
            max_ev,
            exclude_blur: self.hero.exclude_blur,
            sharpness_threshold,
        })
    }

    fn load_hero_page(&mut self) {
        let Some(ref source_dir) = self.hero.source_dir else {
            self.hero.error_text = Some(t(self.language, TextKey::ErrNoSourceDir).to_string());
            return;
        };
        let criteria = match self.build_hero_criteria() {
            Ok(c) => c,
            Err(e) => {
                self.hero.error_text = Some(e.to_string());
                return;
            }
        };
        match HeroSelectEngine::new(source_dir) {
            Ok(engine) => match engine.count_filtered(&criteria) {
                Ok(total) => {
                    self.hero.total_filtered = total;
                    let offset = self.hero.current_page * self.hero.page_size;
                    match engine.query_page(&criteria, self.hero.page_size, offset) {
                        Ok(photos) => {
                            self.hero.page_photos = photos;
                            // Drop previous page GPU textures to keep GPU memory bounded
                            self.hero.page_textures.clear();
                            self.hero.textures_dirty = true;
                            self.hero.error_text = None;
                        }
                        Err(e) => self.hero.error_text = Some(e.to_string()),
                    }
                }
                Err(e) => self.hero.error_text = Some(e.to_string()),
            },
            Err(e) => self.hero.error_text = Some(e.to_string()),
        }
    }

    fn start_hero_copy(&mut self) {
        if self.hero.busy {
            return;
        }
        let (Some(source_dir), Some(dest_dir)) =
            (self.hero.source_dir.clone(), self.hero.dest_dir.clone())
        else {
            self.hero.error_text = Some(t(self.language, TextKey::ErrMissingFolders).to_string());
            return;
        };
        let criteria = match self.build_hero_criteria() {
            Ok(c) => c,
            Err(e) => {
                self.hero.error_text = Some(e.to_string());
                return;
            }
        };

        self.hero.error_text = None;
        self.hero.progress = 0.0;
        self.hero.busy = true;
        self.hero.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.hero.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.hero.rx = Some(rx);

        thread::spawn(move || match HeroSelectEngine::new(&source_dir) {
            Ok(engine) => match engine.query_filenames(&criteria) {
                Ok(filenames) => {
                    let tx_prog = tx.clone();
                    match engine.copy_files(
                        &filenames,
                        &dest_dir,
                        move |done, total| {
                            let _ = tx_prog.send(HeroWorkerMsg::CopyProgress(done, total));
                        },
                        &cancel,
                    ) {
                        Ok(report) => {
                            let _ = tx.send(HeroWorkerMsg::CopyDone(report));
                        }
                        Err(e) => {
                            let _ = tx.send(HeroWorkerMsg::Error(e.to_string()));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(HeroWorkerMsg::Error(e.to_string()));
                }
            },
            Err(e) => {
                let _ = tx.send(HeroWorkerMsg::Error(e.to_string()));
            }
        });
    }

    pub fn start_time_stamper(&mut self) {
        if self.stamper.busy {
            return;
        }
        let (Some(input_dir), Some(output_dir)) = (
            self.stamper.input_dir.clone(),
            self.stamper.output_dir.clone(),
        ) else {
            self.stamper.error_text =
                Some(t(self.language, TextKey::ErrMissingFolders).to_string());
            return;
        };

        let config = WatermarkConfig {
            position: WatermarkPosition::Normalized {
                x_pct: self.stamper.x_pct,
                y_pct: self.stamper.y_pct,
            },
            ..WatermarkConfig::default()
        };

        self.stamper.error_text = None;
        self.stamper.progress = 0.0;
        self.stamper.busy = true;
        self.stamper.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.stamper.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.stamper.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            match stamp_directory(
                input_dir,
                output_dir,
                &config,
                move |done, total, name, _ok| {
                    let _ = tx_prog.send(StampWorkerMsg::Progress(done, total, name.to_string()));
                },
                &cancel,
            ) {
                Ok(report) => {
                    let _ = tx.send(StampWorkerMsg::Done(report));
                }
                Err(e) => {
                    let _ = tx.send(StampWorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    fn load_stamper_preview(&mut self, dir: &PathBuf) {
        self.stamper.preview_image_bytes = None;
        self.stamper.preview_texture = None;
        self.stamper.preview_dirty = true;

        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut jpegs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
                        .unwrap_or(false)
            })
            .collect();
        jpegs.sort();

        if let Some(first) = jpegs.first() {
            if let Ok(img) = image::open(first) {
                let thumb = img.thumbnail(640, 400).to_rgba8();
                let size = [thumb.width() as usize, thumb.height() as usize];
                self.stamper.preview_image_bytes =
                    Some(ColorImage::from_rgba_unmultiplied(size, &thumb));
            }
        }
    }

    pub fn start_sequence_builder(&mut self) {
        if self.sequence.busy {
            return;
        }
        let prefix = self.sequence.prefix.trim().to_string();
        if prefix.is_empty() {
            self.sequence.error_text =
                Some(t(self.language, TextKey::ErrMissingPrefix).to_string());
            return;
        }
        let Some(input_dir) = self.sequence.input_dir.clone() else {
            self.sequence.error_text =
                Some(t(self.language, TextKey::ErrMissingFolders).to_string());
            return;
        };
        let mode = if self.sequence.in_place {
            SequenceMode::InPlace
        } else {
            let Some(out_dir) = self.sequence.output_dir.clone() else {
                self.sequence.error_text =
                    Some(t(self.language, TextKey::ErrMissingFolders).to_string());
                return;
            };
            SequenceMode::CopyTo(out_dir)
        };

        self.sequence.error_text = None;
        self.sequence.progress = 0.0;
        self.sequence.busy = true;
        self.sequence.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.sequence.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.sequence.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            match build_sequence(
                input_dir,
                mode,
                &prefix,
                move |phase, done, total| {
                    let _ = tx_prog.send(SeqWorkerMsg::Progress(phase, done, total));
                },
                &cancel,
            ) {
                Ok(report) => {
                    let _ = tx.send(SeqWorkerMsg::Done(report));
                }
                Err(e) => {
                    let _ = tx.send(SeqWorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    pub fn start_quick_timelapse(&mut self) {
        if self.timelapse.busy {
            return;
        }
        let duration: f64 = match self.timelapse.duration_secs.trim().parse() {
            Ok(v) if v > 0.0 => v,
            _ => {
                self.timelapse.error_text =
                    Some(t(self.language, TextKey::ErrInvalidNumber).to_string());
                return;
            }
        };
        let fps: f64 = match self.timelapse.fps.trim().parse() {
            Ok(v) if v > 0.0 => v,
            _ => {
                self.timelapse.error_text =
                    Some(t(self.language, TextKey::ErrInvalidNumber).to_string());
                return;
            }
        };
        let (Some(source_dir), Some(output_file)) = (
            self.timelapse.source_dir.clone(),
            self.timelapse.output_file.clone(),
        ) else {
            self.timelapse.error_text =
                Some(t(self.language, TextKey::ErrMissingFolders).to_string());
            return;
        };

        let cfg = TimelapseConfig {
            duration_secs: duration,
            fps,
            anti_flicker_fade: self.timelapse.anti_flicker_fade,
            ..TimelapseConfig::default()
        };

        self.timelapse.error_text = None;
        self.timelapse.progress = 0.0;
        self.timelapse.busy = true;
        self.timelapse.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.timelapse.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.timelapse.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            match render_timelapse(
                source_dir,
                output_file,
                &cfg,
                move |done, total| {
                    let _ = tx_prog.send(VideoWorkerMsg::Progress(done, total));
                },
                &cancel,
            ) {
                Ok(report) => {
                    let _ = tx.send(VideoWorkerMsg::Done(report));
                }
                Err(e) => {
                    let _ = tx.send(VideoWorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    pub fn poll_worker_events(&mut self) {
        let lang = self.language;

        if let Some(ref rx) = self.hero.rx {
            let mut finished = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    HeroWorkerMsg::ScanProgress(done, total) => {
                        self.hero.progress = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        self.hero.status_text =
                            format!("{}: {done}/{total}", t(lang, TextKey::Scanning));
                    }
                    HeroWorkerMsg::ScanDone { report, stats } => {
                        self.hero.total_indexed = report.total_files;
                        self.hero.progress = 1.0;
                        self.hero.status_text = if report.cancelled {
                            t(lang, TextKey::Cancelled).to_string()
                        } else {
                            t(lang, TextKey::Completed).to_string()
                        };
                        if let Some((min_ev, max_ev)) = stats.ev_range {
                            self.hero.detected_ev = Some((min_ev, max_ev));
                            self.hero.min_ev = format!("{min_ev}");
                            self.hero.max_ev = format!("{max_ev}");
                        }
                        if let Some((min_d, max_d)) = stats.date_range {
                            self.hero.start_date = min_d;
                            self.hero.end_date = max_d;
                        }
                        if stats.sharpness_mean > 0.0 {
                            self.hero.sharpness_stats =
                                (stats.sharpness_mean, stats.sharpness_recommended);
                            self.hero.sharpness_threshold =
                                format!("{}", stats.sharpness_recommended);
                        } else {
                            self.hero.exclude_blur = false;
                        }
                        finished = true;
                    }
                    HeroWorkerMsg::CopyProgress(done, total) => {
                        self.hero.progress = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        self.hero.status_text =
                            format!("{}: {done}/{total}", t(lang, TextKey::Copying));
                    }
                    HeroWorkerMsg::CopyDone(report) => {
                        self.hero.progress = 1.0;
                        self.hero.status_text = if report.cancelled {
                            t(lang, TextKey::Cancelled).to_string()
                        } else {
                            format!(
                                "{} ({}/{})",
                                t(lang, TextKey::Completed),
                                report.copied + report.skipped,
                                report.total
                            )
                        };
                        finished = true;
                    }
                    HeroWorkerMsg::Error(err) => {
                        self.hero.error_text = Some(err);
                        finished = true;
                    }
                }
            }
            if finished {
                self.hero.busy = false;
                self.hero.rx = None;
            }
        }

        if let Some(ref rx) = self.stamper.rx {
            let mut finished = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    StampWorkerMsg::Progress(done, total, name) => {
                        self.stamper.progress = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        self.stamper.status_text = format!("{name} ({done}/{total})");
                    }
                    StampWorkerMsg::Done(report) => {
                        self.stamper.progress = 1.0;
                        self.stamper.status_text = if report.cancelled {
                            t(lang, TextKey::Cancelled).to_string()
                        } else {
                            format!(
                                "{} ({}/{})",
                                t(lang, TextKey::Completed),
                                report.succeeded,
                                report.total
                            )
                        };
                        finished = true;
                    }
                    StampWorkerMsg::Error(err) => {
                        self.stamper.error_text = Some(err);
                        finished = true;
                    }
                }
            }
            if finished {
                self.stamper.busy = false;
                self.stamper.rx = None;
            }
        }

        if let Some(ref rx) = self.sequence.rx {
            let mut finished = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    SeqWorkerMsg::Progress(phase, done, total) => {
                        self.sequence.progress = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        self.sequence.status_text = format!("{phase:?}: {done}/{total}");
                    }
                    SeqWorkerMsg::Done(report) => {
                        self.sequence.progress = 1.0;
                        self.sequence.status_text = if report.cancelled {
                            t(lang, TextKey::Cancelled).to_string()
                        } else {
                            format!(
                                "{} ({}/{})",
                                t(lang, TextKey::Completed),
                                report.processed,
                                report.total
                            )
                        };
                        finished = true;
                    }
                    SeqWorkerMsg::Error(err) => {
                        self.sequence.error_text = Some(err);
                        finished = true;
                    }
                }
            }
            if finished {
                self.sequence.busy = false;
                self.sequence.rx = None;
            }
        }

        if let Some(ref rx) = self.timelapse.rx {
            let mut finished = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    VideoWorkerMsg::Progress(done, total) => {
                        self.timelapse.progress = if total > 0 {
                            done as f32 / total as f32
                        } else {
                            0.0
                        };
                        self.timelapse.status_text = format!("{done}/{total}");
                    }
                    VideoWorkerMsg::Done(report) => {
                        self.timelapse.progress = 1.0;
                        self.timelapse.status_text = if report.cancelled {
                            t(lang, TextKey::Cancelled).to_string()
                        } else {
                            t(lang, TextKey::Completed).to_string()
                        };
                        finished = true;
                    }
                    VideoWorkerMsg::Error(err) => {
                        self.timelapse.error_text = Some(err);
                        finished = true;
                    }
                }
            }
            if finished {
                self.timelapse.busy = false;
                self.timelapse.rx = None;
            }
        }
    }

    pub fn render_ui(&mut self, ctx: &egui::Context) {
        self.poll_worker_events();
        if self.hero.busy || self.stamper.busy || self.sequence.busy || self.timelapse.busy {
            ctx.request_repaint();
        }

        let lang = self.language;

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(t(lang, TextKey::AppTitle));
                ui.separator();

                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::HeroSelect,
                    t(lang, TextKey::TabHeroSelect),
                );
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::TimeStamper,
                    t(lang, TextKey::TabTimeStamper),
                );
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::SequenceBuilder,
                    t(lang, TextKey::TabSequenceBuilder),
                );
                ui.selectable_value(
                    &mut self.active_tab,
                    ActiveTab::QuickTimelapse,
                    t(lang, TextKey::TabQuickTimelapse),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("lang_selector")
                        .selected_text(match self.language {
                            Language::En => "English",
                            Language::It => "Italiano",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.language, Language::En, "English");
                            ui.selectable_value(&mut self.language, Language::It, "Italiano");
                        });
                    ui.label(t(lang, TextKey::LanguageLabel));
                });
            });
        });

        match self.active_tab {
            ActiveTab::HeroSelect => self.render_hero_select_tab(ctx),
            ActiveTab::TimeStamper => self.render_time_stamper_tab(ctx),
            ActiveTab::SequenceBuilder => self.render_sequence_builder_tab(ctx),
            ActiveTab::QuickTimelapse => self.render_quick_timelapse_tab(ctx),
        }
    }

    fn render_hero_select_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;

        if self.hero.textures_dirty {
            self.hero.page_textures = self
                .hero
                .page_photos
                .iter()
                .enumerate()
                .map(|(idx, photo)| {
                    if photo.thumbnail.is_empty() {
                        return None;
                    }
                    let decoded = image::load_from_memory(&photo.thumbnail).ok()?.to_rgba8();
                    let size = [decoded.width() as usize, decoded.height() as usize];
                    let color_img = ColorImage::from_rgba_unmultiplied(size, &decoded);
                    Some(ctx.load_texture(
                        format!("hero_thumb_{}_{}", self.hero.current_page, idx),
                        color_img,
                        TextureOptions::LINEAR,
                    ))
                })
                .collect();
            self.hero.textures_dirty = false;
        }

        egui::SidePanel::left("hero_left")
            .default_width(300.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading(t(lang, TextKey::FilterConfigTitle));
                    ui.add_space(6.0);

                    if ui.button(t(lang, TextKey::SelectSource)).clicked() && !self.hero.busy {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.start_hero_scan(dir);
                        }
                    }
                    ui.small(
                        self.hero
                            .source_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                    );

                    if ui.button(t(lang, TextKey::SelectDestination)).clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.hero.dest_dir = Some(dir);
                        }
                    }
                    ui.small(
                        self.hero
                            .dest_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                    );

                    ui.separator();
                    ui.label(RichText::new(t(lang, TextKey::DateRangeLabel)).strong());
                    ui.text_edit_singleline(&mut self.hero.start_date);
                    ui.text_edit_singleline(&mut self.hero.end_date);

                    ui.label(RichText::new(t(lang, TextKey::TimeRangeLabel)).strong());
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.hero.start_time).desired_width(70.0));
                        ui.label(t(lang, TextKey::To));
                        ui.add(egui::TextEdit::singleline(&mut self.hero.end_time).desired_width(70.0));
                    });

                    ui.label(RichText::new(t(lang, TextKey::WeekdaysLabel)).strong());
                    let day_keys = [
                        TextKey::Mon,
                        TextKey::Tue,
                        TextKey::Wed,
                        TextKey::Thu,
                        TextKey::Fri,
                        TextKey::Sat,
                        TextKey::Sun,
                    ];
                    ui.horizontal_wrapped(|ui| {
                        for (i, key) in day_keys.iter().enumerate() {
                            ui.checkbox(&mut self.hero.days_enabled[i], t(lang, *key));
                        }
                    });

                    ui.separator();
                    ui.label(RichText::new(t(lang, TextKey::EvFilterTitle)).strong());
                    if let Some((lo, hi)) = self.hero.detected_ev {
                        ui.small(format!("{} {lo:.2} - {hi:.2}", t(lang, TextKey::DetectedRange)));
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.hero.min_ev).desired_width(70.0));
                        ui.label(t(lang, TextKey::To));
                        ui.add(egui::TextEdit::singleline(&mut self.hero.max_ev).desired_width(70.0));
                    });

                    ui.separator();
                    ui.label(RichText::new(t(lang, TextKey::QualityControlTitle)).strong());
                    ui.checkbox(
                        &mut self.hero.exclude_blur,
                        t(lang, TextKey::ExcludeBlurCheckbox),
                    );
                    ui.horizontal(|ui| {
                        ui.label(t(lang, TextKey::SharpnessThreshold));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.hero.sharpness_threshold)
                                .desired_width(70.0),
                        );
                    });
                    let (mean, rec) = self.hero.sharpness_stats;
                    ui.small(format!(
                        "{} {mean:.2} / {rec:.2}",
                        t(lang, TextKey::DatasetSharpnessInfo)
                    ));

                    ui.separator();
                    ui.add(egui::ProgressBar::new(self.hero.progress).show_percentage());
                    let status = if self.hero.status_text.is_empty() {
                        t(lang, TextKey::Ready)
                    } else {
                        &self.hero.status_text
                    };
                    ui.label(status);
                    if let Some(ref err) = self.hero.error_text {
                        ui.colored_label(Color32::LIGHT_RED, err);
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let total_pages = (self.hero.total_filtered.div_ceil(self.hero.page_size)).max(1);

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.hero.current_page > 0,
                        egui::Button::new(t(lang, TextKey::PrevPage)),
                    )
                    .clicked()
                {
                    self.hero.current_page -= 1;
                    self.load_hero_page();
                }

                ui.label(format!(
                    "{} {} / {}",
                    t(lang, TextKey::PageLabel),
                    self.hero.current_page + 1,
                    total_pages
                ));

                if ui
                    .add_enabled(
                        self.hero.current_page + 1 < total_pages,
                        egui::Button::new(t(lang, TextKey::NextPage)),
                    )
                    .clicked()
                {
                    self.hero.current_page += 1;
                    self.load_hero_page();
                }

                ui.separator();
                ui.label(format!(
                    "{} {} / {}",
                    t(lang, TextKey::ShowingCount),
                    self.hero.total_filtered,
                    self.hero.total_indexed
                ));
            });

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.hero.busy, egui::Button::new(t(lang, TextKey::ApplyFilters)))
                    .clicked()
                {
                    self.apply_hero_filters();
                }

                if self.hero.busy {
                    if ui
                        .button(RichText::new(t(lang, TextKey::Cancel)).color(Color32::LIGHT_RED))
                        .clicked()
                    {
                        self.hero.cancel_flag.store(true, Ordering::Relaxed);
                        self.hero.status_text = t(lang, TextKey::Cancelling).to_string();
                    }
                } else if ui
                    .add_enabled(
                        self.hero.total_filtered > 0 && self.hero.dest_dir.is_some(),
                        egui::Button::new(t(lang, TextKey::CopyFilteredPhotos)),
                    )
                    .clicked()
                {
                    self.start_hero_copy();
                }
            });

            ui.separator();

            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("hero_thumb_grid")
                    .spacing([12.0, 12.0])
                    .show(ui, |ui| {
                        for (idx, photo) in self.hero.page_photos.iter().enumerate() {
                            ui.vertical(|ui| {
                                if let Some(Some(tex)) = self.hero.page_textures.get(idx) {
                                    let sz = tex.size_vec2();
                                    let scale = 180.0 / sz.y.max(1.0);
                                    ui.image((tex.id(), Vec2::new(sz.x * scale, 180.0)));
                                }
                                ui.small(&photo.filename);
                                ui.small(&photo.date_taken);
                            });
                            if (idx + 1) % HERO_GRID_COLS == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        });
    }

    fn render_time_stamper_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;

        if self.stamper.preview_dirty {
            self.stamper.preview_texture = self.stamper.preview_image_bytes.as_ref().map(|img| {
                ctx.load_texture("stamper_preview", img.clone(), TextureOptions::LINEAR)
            });
            self.stamper.preview_dirty = false;
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(t(lang, TextKey::TimeStamperTitle));
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                if ui.button(t(lang, TextKey::SelectInputFolder)).clicked() && !self.stamper.busy {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.load_stamper_preview(&dir);
                        self.stamper.input_dir = Some(dir);
                    }
                }
                ui.label(
                    self.stamper
                        .input_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                );
            });

            ui.horizontal(|ui| {
                if ui.button(t(lang, TextKey::SelectOutputFolder)).clicked() && !self.stamper.busy {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.stamper.output_dir = Some(dir);
                    }
                }
                ui.label(
                    self.stamper
                        .output_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                );
            });

            ui.separator();
            ui.label(format!(
                "{} X={:.0}%  Y={:.0}%  —  {}",
                t(lang, TextKey::PositionLabel),
                self.stamper.x_pct * 100.0,
                self.stamper.y_pct * 100.0,
                t(lang, TextKey::DragHint)
            ));

            // Interactive draggable preview canvas
            let preview_size = self
                .stamper
                .preview_texture
                .as_ref()
                .map(|tex| tex.size_vec2())
                .unwrap_or(Vec2::new(480.0, 300.0));

            let (rect, _resp) = ui.allocate_exact_size(preview_size, Sense::hover());
            let painter = ui.painter_at(rect);

            if let Some(ref tex) = self.stamper.preview_texture {
                painter.image(
                    tex.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                painter.rect_filled(rect, 4.0, Color32::from_gray(35));
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    t(lang, TextKey::PreviewUnavailable),
                    egui::FontId::proportional(14.0),
                    Color32::LIGHT_GRAY,
                );
            }

            // Draggable timestamp overlay box
            let box_size = Vec2::new(110.0, 40.0);
            let box_x = rect.min.x + (self.stamper.x_pct * (rect.width() - box_size.x)).max(0.0);
            let box_y = rect.min.y + (self.stamper.y_pct * (rect.height() - box_size.y)).max(0.0);
            let box_rect = Rect::from_min_size(Pos2::new(box_x, box_y), box_size);

            let drag_resp = ui.interact(
                box_rect,
                egui::Id::new("timestamp_drag_box"),
                Sense::drag(),
            );
            if drag_resp.dragged() {
                let delta = drag_resp.drag_delta();
                let (nx, ny) = drag_delta_to_normalized(
                    self.stamper.x_pct,
                    self.stamper.y_pct,
                    delta.x,
                    delta.y,
                    (rect.width() - box_size.x).max(1.0),
                    (rect.height() - box_size.y).max(1.0),
                );
                self.stamper.x_pct = nx;
                self.stamper.y_pct = ny;
            }

            painter.rect_stroke(box_rect, 2.0, Stroke::new(2.0_f32, Color32::RED));
            painter.text(
                box_rect.center(),
                egui::Align2::CENTER_CENTER,
                "2025/06/15\n14:30:05",
                egui::FontId::monospace(12.0),
                Color32::RED,
            );

            ui.add_space(10.0);
            ui.add(egui::ProgressBar::new(self.stamper.progress).show_percentage());
            let status = if self.stamper.status_text.is_empty() {
                t(lang, TextKey::Ready)
            } else {
                &self.stamper.status_text
            };
            ui.label(status);
            if let Some(ref err) = self.stamper.error_text {
                ui.colored_label(Color32::LIGHT_RED, err);
            }

            ui.add_space(8.0);
            if self.stamper.busy {
                if ui
                    .button(RichText::new(t(lang, TextKey::Cancel)).color(Color32::LIGHT_RED))
                    .clicked()
                {
                    self.stamper.cancel_flag.store(true, Ordering::Relaxed);
                    self.stamper.status_text = t(lang, TextKey::Cancelling).to_string();
                }
            } else if ui.button(t(lang, TextKey::StartWatermark)).clicked() {
                self.start_time_stamper();
            }
        });
    }

    fn render_sequence_builder_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(t(lang, TextKey::SequenceBuilderTitle));
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                if ui.button(t(lang, TextKey::SelectInputFolder)).clicked() && !self.sequence.busy {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.sequence.input_dir = Some(dir);
                    }
                }
                ui.label(
                    self.sequence
                        .input_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                );
            });

            if !self.sequence.in_place {
                ui.horizontal(|ui| {
                    if ui.button(t(lang, TextKey::SelectOutputFolder)).clicked()
                        && !self.sequence.busy
                    {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.sequence.output_dir = Some(dir);
                        }
                    }
                    ui.label(
                        self.sequence
                            .output_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                    );
                });
            }

            ui.checkbox(
                &mut self.sequence.in_place,
                t(lang, TextKey::InPlaceCheckbox),
            );

            ui.horizontal(|ui| {
                ui.label(t(lang, TextKey::FilePrefixLabel));
                ui.text_edit_singleline(&mut self.sequence.prefix);
            });

            ui.add_space(10.0);
            ui.add(egui::ProgressBar::new(self.sequence.progress).show_percentage());
            let status = if self.sequence.status_text.is_empty() {
                t(lang, TextKey::Ready)
            } else {
                &self.sequence.status_text
            };
            ui.label(status);
            if let Some(ref err) = self.sequence.error_text {
                ui.colored_label(Color32::LIGHT_RED, err);
            }

            ui.add_space(10.0);
            if self.sequence.busy {
                if ui
                    .button(RichText::new(t(lang, TextKey::Cancel)).color(Color32::LIGHT_RED))
                    .clicked()
                {
                    self.sequence.cancel_flag.store(true, Ordering::Relaxed);
                    self.sequence.status_text = t(lang, TextKey::Cancelling).to_string();
                }
            } else if ui.button(t(lang, TextKey::StartSequenceExport)).clicked() {
                self.start_sequence_builder();
            }
        });
    }

    fn render_quick_timelapse_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(t(lang, TextKey::QuickTimelapseTitle));
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                if ui.button(t(lang, TextKey::SelectSource)).clicked() && !self.timelapse.busy {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.timelapse.source_dir = Some(dir);
                    }
                }
                ui.label(
                    self.timelapse
                        .source_dir
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t(lang, TextKey::NoFolderSelected).to_string()),
                );
            });

            ui.horizontal(|ui| {
                if ui.button(t(lang, TextKey::ChooseVideoOutput)).clicked() && !self.timelapse.busy
                {
                    if let Some(file) = rfd::FileDialog::new()
                        .add_filter("MP4 Video", &["mp4"])
                        .set_file_name("timelapse.mp4")
                        .save_file()
                    {
                        self.timelapse.output_file = Some(file);
                    }
                }
                ui.label(
                    self.timelapse
                        .output_file
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t(lang, TextKey::NoFileSelected).to_string()),
                );
            });

            ui.horizontal(|ui| {
                ui.label(t(lang, TextKey::DurationSecsLabel));
                ui.add(
                    egui::TextEdit::singleline(&mut self.timelapse.duration_secs)
                        .desired_width(60.0),
                );
                ui.label(t(lang, TextKey::FpsLabel));
                egui::ComboBox::from_id_salt("fps_combo")
                    .selected_text(&self.timelapse.fps)
                    .show_ui(ui, |ui| {
                        for v in ["24", "25", "30", "60"] {
                            ui.selectable_value(&mut self.timelapse.fps, v.to_string(), v);
                        }
                    });
            });

            ui.checkbox(
                &mut self.timelapse.anti_flicker_fade,
                t(lang, TextKey::AntiFlickerFadeCheckbox),
            );

            ui.add_space(10.0);
            ui.add(egui::ProgressBar::new(self.timelapse.progress).show_percentage());
            let status = if self.timelapse.status_text.is_empty() {
                t(lang, TextKey::Ready)
            } else {
                &self.timelapse.status_text
            };
            ui.label(status);
            if let Some(ref err) = self.timelapse.error_text {
                ui.colored_label(Color32::LIGHT_RED, err);
            }

            ui.add_space(10.0);
            if self.timelapse.busy {
                if ui
                    .button(RichText::new(t(lang, TextKey::Cancel)).color(Color32::LIGHT_RED))
                    .clicked()
                {
                    self.timelapse.cancel_flag.store(true, Ordering::Relaxed);
                    self.timelapse.status_text = t(lang, TextKey::Cancelling).to_string();
                }
            } else if ui.button(t(lang, TextKey::GenerateTimelapse)).clicked() {
                self.start_quick_timelapse();
            }
        });
    }
}

impl eframe::App for HerolapseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_ui(ctx);
    }
}
