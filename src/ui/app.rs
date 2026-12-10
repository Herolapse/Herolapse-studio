use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use egui::{
    Align, Color32, ColorImage, Frame, ImageSource, Layout, Margin, Pos2, Rect, RichText, Rounding,
    Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::core::hero_select::{
    CopyReport, DatasetStats, FilterCriteria, FilteredPhoto, HeroSelectEngine, Histogram,
    PhotoMetadata,
};
use crate::core::indexer::{format_scan_throughput, PhotoIndexer, ScanReport};
use crate::core::quick_timelapse::{
    default_ffmpeg_install_path, default_ffmpeg_search_dirs, download_ffmpeg_to,
    ffmpeg_release_download_url, is_ffmpeg_available, render_timelapse, render_timelapse_from_list,
    TimelapseConfig, TimelapseReport,
};
use crate::core::sequence_builder::{
    build_sequence, build_sequence_from_list, SequenceMode, SequencePhase, SequenceReport,
};
use crate::core::settings::{default_settings_path, AppSettings, FilterPreset};
use crate::core::time_stamper::{
    stamp_directory, stamp_file_list, StampReport, WatermarkConfig, WatermarkPosition,
};
use crate::error::{AppError, Result};
use crate::ui::i18n::{t, Language, TextKey};
use crate::ui::icons::{IconCache, IconKind};
use crate::ui::theme::{
    self, apply_studio_theme, card_frame, generate_ambient_background, load_embedded_brand_logo,
    toggle_switch, transparent_panel_frame, ACCENT_PRIMARY, ACCENT_SOFT, CARD_BG, CARD_BORDER,
    CORNER_RADIUS, DANGER_PRIMARY, HOVER_BG, INPUT_BG, INPUT_BORDER, SUCCESS_PRIMARY, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};

const EMBEDDED_ICON_BYTES: &[u8] = include_bytes!("../../assets/herolapse.ico");
const HERO_PAGE_SIZE: usize = 50;

pub const COMPACT_HEADER_BREAKPOINT: f32 = 1050.0;
pub const COMPACT_SIDEBAR_BREAKPOINT: f32 = 880.0;
pub const COMPACT_SUMMARY_BREAKPOINT: f32 = 520.0;

pub fn is_compact_header(viewport_width: f32) -> bool {
    viewport_width.is_finite() && viewport_width < COMPACT_HEADER_BREAKPOINT
}

pub fn is_compact_sidebar(viewport_width: f32) -> bool {
    viewport_width.is_finite() && viewport_width < COMPACT_SIDEBAR_BREAKPOINT
}

pub fn compute_gallery_columns(usable_width: f32) -> usize {
    if !usable_width.is_finite() || usable_width < 420.0 {
        1
    } else if usable_width < 720.0 {
        2
    } else {
        ((usable_width / 300.0).floor() as usize).clamp(3, 5)
    }
}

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

pub fn fit_preview_size(img_w: f32, img_h: f32, avail_w: f32, avail_h: f32) -> Vec2 {
    if !img_w.is_finite()
        || !img_h.is_finite()
        || !avail_w.is_finite()
        || !avail_h.is_finite()
        || img_w <= 0.0
        || img_h <= 0.0
        || avail_w <= 0.0
        || avail_h <= 0.0
    {
        return Vec2::ZERO;
    }
    let max_w = avail_w * 0.92;
    let max_h = avail_h * 0.92;
    let scale = (max_w / img_w).min(max_h / img_h);
    Vec2::new(img_w * scale, img_h * scale)
}

enum HeroWorkerMsg {
    ScanProgress(usize, usize),
    ScanDone {
        report: ScanReport,
        stats: DatasetStats,
        ev_hist: Option<Histogram>,
        sharp_hist: Option<Histogram>,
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
    FfmpegDownloadDone(Result<PathBuf>),
    Error(String),
}

struct HeroSelectTabState {
    source_dir: Option<PathBuf>,
    dest_dir: Option<PathBuf>,
    fast_nas_mode: bool,
    start_date: String,
    end_date: String,
    start_time: String,
    end_time: String,
    days_enabled: [bool; 7],
    min_ev: String,
    max_ev: String,
    detected_ev: Option<(f64, f64)>,
    ev_histogram: Option<Histogram>,
    exclude_blur: bool,
    sharpness_threshold: String,
    sharpness_stats: (f64, f64),
    sharpness_histogram: Option<Histogram>,
    preset_name_input: String,
    selected_preset: Option<String>,
    current_page: usize,
    page_size: usize,
    total_filtered: usize,
    total_indexed: usize,
    page_photos: Vec<FilteredPhoto>,
    page_textures: Vec<Option<TextureHandle>>,
    textures_dirty: bool,
    excluded_count: usize,
    lightbox_index: Option<usize>,
    lightbox_texture: Option<TextureHandle>,
    lightbox_meta: Option<PhotoMetadata>,
    lightbox_dirty: bool,
    progress: f32,
    status_text: String,
    scan_started_at: Option<Instant>,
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
            fast_nas_mode: false,
            start_date: today.clone(),
            end_date: today,
            start_time: "08:00".to_string(),
            end_time: "18:00".to_string(),
            days_enabled: [true, true, true, true, true, false, false],
            min_ev: "-20.0".to_string(),
            max_ev: "20.0".to_string(),
            detected_ev: None,
            ev_histogram: None,
            exclude_blur: true,
            sharpness_threshold: "0.0".to_string(),
            sharpness_stats: (0.0, 0.0),
            sharpness_histogram: None,
            preset_name_input: String::new(),
            selected_preset: None,
            current_page: 0,
            page_size: HERO_PAGE_SIZE,
            total_filtered: 0,
            total_indexed: 0,
            page_photos: Vec::new(),
            page_textures: Vec::new(),
            textures_dirty: false,
            excluded_count: 0,
            lightbox_index: None,
            lightbox_texture: None,
            lightbox_meta: None,
            lightbox_dirty: false,
            progress: 0.0,
            status_text: String::new(),
            scan_started_at: None,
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
    filtered_files: Option<Vec<String>>,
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
            filtered_files: None,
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
    filtered_files: Option<Vec<String>>,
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
            filtered_files: None,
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
    filtered_files: Option<Vec<String>>,
    duration_secs: String,
    fps: String,
    anti_flicker_fade: bool,
    show_ffmpeg_download_modal: bool,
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
            filtered_files: None,
            duration_secs: "10".to_string(),
            fps: "30".to_string(),
            anti_flicker_fade: true,
            show_ffmpeg_download_modal: false,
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
    compact_filters_open: bool,
    settings: AppSettings,
    persist_settings: bool,
    bg_texture: Option<TextureHandle>,
    logo_texture: Option<TextureHandle>,
    icons: IconCache,
    theme_applied: bool,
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
            compact_filters_open: false,
            settings: AppSettings::default(),
            persist_settings: false,
            bg_texture: None,
            logo_texture: None,
            icons: IconCache::default(),
            theme_applied: false,
            hero: HeroSelectTabState::default(),
            stamper: TimeStamperTabState::default(),
            sequence: SequenceBuilderTabState::default(),
            timelapse: QuickTimelapseTabState::default(),
        }
    }

    pub fn set_compact_filters_open(&mut self, open: bool) {
        self.compact_filters_open = open;
    }

    pub fn is_compact_filters_open(&self) -> bool {
        self.compact_filters_open
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_studio_theme(&cc.egui_ctx);
        let mut app = Self::new_headless();
        app.theme_applied = true;
        app.persist_settings = true;
        if let Ok(loaded) = AppSettings::load_from_path(&default_settings_path()) {
            app.language = if loaded.language == "it" {
                Language::It
            } else {
                Language::En
            };
            app.hero.fast_nas_mode = loaded.fast_nas_mode;
            app.settings = loaded;
        }
        app
    }

    fn save_settings_if_enabled(&mut self) {
        if !self.persist_settings {
            return;
        }
        self.settings.language = match self.language {
            Language::En => "en".to_string(),
            Language::It => "it".to_string(),
        };
        self.settings.fast_nas_mode = self.hero.fast_nas_mode;
        let _ = self.settings.save_to_path(&default_settings_path());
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

    pub fn open_lightbox_at(&mut self, index: usize) {
        if index < self.hero.page_photos.len() {
            self.hero.lightbox_index = Some(index);
            self.hero.lightbox_dirty = true;
            self.hero.lightbox_meta = self.load_lightbox_metadata(index);
        }
    }

    pub fn close_lightbox(&mut self) {
        self.hero.lightbox_index = None;
        self.hero.lightbox_texture = None;
        self.hero.lightbox_meta = None;
        self.hero.lightbox_dirty = false;
    }

    pub fn lightbox_next(&mut self) {
        if let Some(idx) = self.hero.lightbox_index {
            if idx + 1 < self.hero.page_photos.len() {
                self.open_lightbox_at(idx + 1);
            }
        }
    }

    pub fn lightbox_prev(&mut self) {
        if let Some(idx) = self.hero.lightbox_index {
            if idx > 0 {
                self.open_lightbox_at(idx - 1);
            }
        }
    }

    pub fn lightbox_active_filename(&self) -> Option<&str> {
        let idx = self.hero.lightbox_index?;
        self.hero.page_photos.get(idx).map(|p| p.filename.as_str())
    }

    pub fn toggle_lightbox_exclude(&mut self) {
        let Some(idx) = self.hero.lightbox_index else {
            return;
        };
        let Some(filename) = self.hero.page_photos.get(idx).map(|p| p.filename.clone()) else {
            return;
        };
        let Some(ref source_dir) = self.hero.source_dir else {
            return;
        };
        if let Ok(engine) = HeroSelectEngine::new(source_dir) {
            let currently = engine.is_photo_excluded(&filename).unwrap_or(false);
            if engine.set_photo_excluded(&filename, !currently).is_ok() {
                self.hero.excluded_count = engine.excluded_count().unwrap_or(0);
                self.load_hero_page();
                if self.hero.page_photos.is_empty() {
                    self.close_lightbox();
                } else {
                    let next_idx = idx.min(self.hero.page_photos.len() - 1);
                    self.open_lightbox_at(next_idx);
                }
            }
        }
    }

    fn load_lightbox_metadata(&self, index: usize) -> Option<PhotoMetadata> {
        let source_dir = self.hero.source_dir.as_ref()?;
        let filename = &self.hero.page_photos.get(index)?.filename;
        HeroSelectEngine::new(source_dir)
            .ok()?
            .get_photo_metadata(filename)
            .ok()?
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
        self.hero.scan_started_at = Some(Instant::now());
        self.hero.busy = true;
        self.hero.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.hero.cancel_flag);
        let fast_nas = self.hero.fast_nas_mode;
        let (tx, rx) = mpsc::channel();
        self.hero.rx = Some(rx);

        thread::spawn(move || match PhotoIndexer::new(&dir) {
            Ok(indexer) => {
                let indexer = indexer.with_fast_nas_mode(fast_nas);
                let tx_prog = tx.clone();
                match indexer.scan_directory(
                    move |done, total| {
                        let _ = tx_prog.send(HeroWorkerMsg::ScanProgress(done, total));
                    },
                    &cancel,
                ) {
                    Ok(report) => {
                        let engine = HeroSelectEngine::new(&dir).ok();
                        let stats = engine
                            .as_ref()
                            .and_then(|e| e.dataset_stats().ok())
                            .unwrap_or(DatasetStats {
                                ev_range: None,
                                date_range: None,
                                sharpness_mean: 0.0,
                                sharpness_recommended: 0.0,
                            });
                        let ev_hist = engine
                            .as_ref()
                            .and_then(|e| e.ev100_histogram(24).ok().flatten());
                        let sharp_hist = engine
                            .as_ref()
                            .and_then(|e| e.sharpness_histogram(24).ok().flatten());
                        let _ = tx.send(HeroWorkerMsg::ScanDone {
                            report,
                            stats,
                            ev_hist,
                            sharp_hist,
                        });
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
            Ok(engine) => {
                self.hero.excluded_count = engine.excluded_count().unwrap_or(0);
                match engine.count_filtered(&criteria) {
                    Ok(total) => {
                        self.hero.total_filtered = total;
                        let offset = self.hero.current_page * self.hero.page_size;
                        match engine.query_page(&criteria, self.hero.page_size, offset) {
                            Ok(photos) => {
                                self.hero.page_photos = photos;
                                self.hero.page_textures.clear();
                                self.hero.textures_dirty = true;
                                self.hero.error_text = None;
                            }
                            Err(e) => self.hero.error_text = Some(e.to_string()),
                        }
                    }
                    Err(e) => self.hero.error_text = Some(e.to_string()),
                }
            }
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
        self.hero.scan_started_at = Some(Instant::now());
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

    fn collect_hero_filtered_handoff(&mut self) -> Option<(PathBuf, Vec<String>)> {
        let source_dir = self.hero.source_dir.clone()?;
        let criteria = match self.build_hero_criteria() {
            Ok(c) => c,
            Err(e) => {
                self.hero.error_text = Some(e.to_string());
                return None;
            }
        };
        let engine = match HeroSelectEngine::new(&source_dir) {
            Ok(e) => e,
            Err(e) => {
                self.hero.error_text = Some(e.to_string());
                return None;
            }
        };
        match engine.query_filenames(&criteria) {
            Ok(files) if !files.is_empty() => Some((source_dir, files)),
            Ok(_) => None,
            Err(e) => {
                self.hero.error_text = Some(e.to_string());
                None
            }
        }
    }

    pub fn send_hero_to_time_stamper(&mut self) {
        if let Some((source_dir, files)) = self.collect_hero_filtered_handoff() {
            self.load_stamper_preview(&source_dir);
            self.stamper.input_dir = Some(source_dir);
            self.stamper.filtered_files = Some(files);
            self.active_tab = ActiveTab::TimeStamper;
        }
    }

    pub fn send_hero_to_sequence_builder(&mut self) {
        if let Some((source_dir, files)) = self.collect_hero_filtered_handoff() {
            self.sequence.input_dir = Some(source_dir);
            self.sequence.filtered_files = Some(files);
            self.active_tab = ActiveTab::SequenceBuilder;
        }
    }

    pub fn send_hero_to_quick_timelapse(&mut self) {
        if let Some((source_dir, files)) = self.collect_hero_filtered_handoff() {
            self.timelapse.source_dir = Some(source_dir);
            self.timelapse.filtered_files = Some(files);
            self.active_tab = ActiveTab::QuickTimelapse;
        }
    }

    pub fn active_filtered_handoff_count(&self, tab: ActiveTab) -> Option<usize> {
        match tab {
            ActiveTab::HeroSelect => None,
            ActiveTab::TimeStamper => self.stamper.filtered_files.as_ref().map(Vec::len),
            ActiveTab::SequenceBuilder => self.sequence.filtered_files.as_ref().map(Vec::len),
            ActiveTab::QuickTimelapse => self.timelapse.filtered_files.as_ref().map(Vec::len),
        }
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
        let filtered_files = self.stamper.filtered_files.clone();

        self.stamper.error_text = None;
        self.stamper.progress = 0.0;
        self.stamper.busy = true;
        self.stamper.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.stamper.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.stamper.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            let result = if let Some(files) = filtered_files {
                stamp_file_list(
                    input_dir,
                    &files,
                    output_dir,
                    &config,
                    move |done, total, name, _ok| {
                        let _ =
                            tx_prog.send(StampWorkerMsg::Progress(done, total, name.to_string()));
                    },
                    &cancel,
                )
            } else {
                stamp_directory(
                    input_dir,
                    output_dir,
                    &config,
                    move |done, total, name, _ok| {
                        let _ =
                            tx_prog.send(StampWorkerMsg::Progress(done, total, name.to_string()));
                    },
                    &cancel,
                )
            };
            match result {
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
                let thumb = img.thumbnail(1440, 960).to_rgba8();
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

        let filtered_files = self.sequence.filtered_files.clone();
        self.sequence.error_text = None;
        self.sequence.progress = 0.0;
        self.sequence.busy = true;
        self.sequence.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.sequence.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.sequence.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            let result = if let Some(files) = filtered_files {
                build_sequence_from_list(
                    input_dir,
                    &files,
                    mode,
                    &prefix,
                    move |phase, done, total| {
                        let _ = tx_prog.send(SeqWorkerMsg::Progress(phase, done, total));
                    },
                    &cancel,
                )
            } else {
                build_sequence(
                    input_dir,
                    mode,
                    &prefix,
                    move |phase, done, total| {
                        let _ = tx_prog.send(SeqWorkerMsg::Progress(phase, done, total));
                    },
                    &cancel,
                )
            };
            match result {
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

        if !is_ffmpeg_available("ffmpeg", &default_ffmpeg_search_dirs()) {
            self.timelapse.show_ffmpeg_download_modal = true;
            return;
        }

        let cfg = TimelapseConfig {
            duration_secs: duration,
            fps,
            anti_flicker_fade: self.timelapse.anti_flicker_fade,
            ..TimelapseConfig::default()
        };

        let filtered_files = self.timelapse.filtered_files.clone();
        self.timelapse.error_text = None;
        self.timelapse.progress = 0.0;
        self.timelapse.busy = true;
        self.timelapse.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.timelapse.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.timelapse.rx = Some(rx);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            let result = if let Some(files) = filtered_files {
                render_timelapse_from_list(
                    source_dir,
                    &files,
                    output_file,
                    &cfg,
                    move |done, total| {
                        let _ = tx_prog.send(VideoWorkerMsg::Progress(done, total));
                    },
                    &cancel,
                )
            } else {
                render_timelapse(
                    source_dir,
                    output_file,
                    &cfg,
                    move |done, total| {
                        let _ = tx_prog.send(VideoWorkerMsg::Progress(done, total));
                    },
                    &cancel,
                )
            };
            match result {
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
                        let extra = self
                            .hero
                            .scan_started_at
                            .map(|t0| {
                                format_scan_throughput(
                                    done,
                                    total.saturating_sub(done),
                                    t0.elapsed().as_secs_f64(),
                                )
                            })
                            .unwrap_or_default();
                        self.hero.status_text = if extra.is_empty() {
                            format!("{}: {done}/{total}", t(lang, TextKey::Scanning))
                        } else {
                            format!("{}: {done}/{total} ({extra})", t(lang, TextKey::Scanning))
                        };
                    }
                    HeroWorkerMsg::ScanDone {
                        report,
                        stats,
                        ev_hist,
                        sharp_hist,
                    } => {
                        self.hero.total_indexed = report.total_files;
                        self.hero.ev_histogram = ev_hist;
                        self.hero.sharpness_histogram = sharp_hist;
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
                    VideoWorkerMsg::FfmpegDownloadDone(res) => {
                        match res {
                            Ok(_) => {
                                self.timelapse.progress = 1.0;
                                self.timelapse.status_text =
                                    t(lang, TextKey::FfmpegDownloadComplete).to_string();
                                self.timelapse.error_text = None;
                            }
                            Err(AppError::Cancelled) => {
                                self.timelapse.status_text =
                                    t(lang, TextKey::Cancelled).to_string();
                            }
                            Err(e) => {
                                self.timelapse.error_text = Some(e.to_string());
                            }
                        }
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

    fn ensure_theme_and_textures(&mut self, ctx: &egui::Context) {
        if !self.theme_applied {
            apply_studio_theme(ctx);
            self.theme_applied = true;
        }
        if self.bg_texture.is_none() {
            if let Ok(bg) = generate_ambient_background(256, 144) {
                self.bg_texture = Some(ctx.load_texture("ambient_bg", bg, TextureOptions::LINEAR));
            }
        }
        if self.logo_texture.is_none() {
            if let Ok(logo) = load_embedded_brand_logo(64) {
                self.logo_texture =
                    Some(ctx.load_texture("brand_logo", logo, TextureOptions::LINEAR));
            }
        }
    }

    fn paint_ambient_background(&self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::background());
        if let Some(ref bg_tex) = self.bg_texture {
            painter.image(
                bg_tex.id(),
                screen,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            painter.rect_filled(screen, 0.0, theme::CANVAS_BG);
        }
    }

    pub fn render_ui(&mut self, ctx: &egui::Context) {
        self.ensure_theme_and_textures(ctx);
        self.poll_worker_events();
        if self.hero.busy || self.stamper.busy || self.sequence.busy || self.timelapse.busy {
            ctx.request_repaint();
        }

        self.paint_ambient_background(ctx);

        let lang = self.language;
        let screen_w = ctx.screen_rect().width();
        let compact_header = is_compact_header(screen_w);

        let tabs = [
            (
                ActiveTab::HeroSelect,
                TextKey::TabHeroSelect,
                IconKind::Grid,
            ),
            (
                ActiveTab::TimeStamper,
                TextKey::TabTimeStamper,
                IconKind::Clock,
            ),
            (
                ActiveTab::SequenceBuilder,
                TextKey::TabSequenceBuilder,
                IconKind::Sequence,
            ),
            (
                ActiveTab::QuickTimelapse,
                TextKey::TabQuickTimelapse,
                IconKind::Video,
            ),
        ];

        // Divider-free top navigation bar (1-row desktop / 2-row compact)
        egui::TopBottomPanel::top("top_bar")
            .frame(transparent_panel_frame().inner_margin(Margin::symmetric(18.0, 10.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                if compact_header {
                    // Row 1: Brand left, Language right
                    ui.horizontal(|ui| {
                        if let Some(ref logo) = self.logo_texture {
                            ui.image((logo.id(), Vec2::splat(26.0)));
                        }
                        ui.label(
                            RichText::new(t(lang, TextKey::AppTitle))
                                .size(16.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let prev_lang = self.language;
                            egui::ComboBox::from_id_salt("lang_selector")
                                .selected_text(match self.language {
                                    Language::En => "English",
                                    Language::It => "Italiano",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.language,
                                        Language::En,
                                        "English",
                                    );
                                    ui.selectable_value(
                                        &mut self.language,
                                        Language::It,
                                        "Italiano",
                                    );
                                });
                            if self.language != prev_lang {
                                self.save_settings_if_enabled();
                            }
                        });
                    });

                    ui.add_space(6.0);

                    // Row 2: Wrapping tab switcher
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        for (tab, key, icon_kind) in tabs {
                            let active = self.active_tab == tab;
                            let fill = if active {
                                ACCENT_PRIMARY
                            } else {
                                Color32::TRANSPARENT
                            };
                            let text_color = if active {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            };
                            let label = RichText::new(t(lang, key))
                                .size(13.5)
                                .color(text_color)
                                .strong();
                            let btn = if let Some(tex) = self.icons.get(ctx, icon_kind, active) {
                                egui::Button::image_and_text(
                                    ImageSource::from((tex.id(), Vec2::splat(15.0))),
                                    label,
                                )
                            } else {
                                egui::Button::new(label)
                            }
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .fill(fill)
                            .stroke(Stroke::NONE)
                            .rounding(Rounding::same(CORNER_RADIUS))
                            .min_size(Vec2::new(0.0, 34.0));
                            if ui.add(btn).clicked() {
                                self.active_tab = tab;
                            }
                        }
                    });
                } else {
                    let bar_rect = ui.allocate_space(Vec2::new(ui.available_width(), 40.0)).1;

                    // Left: SVG brand logo + Herolapse Studio
                    ui.allocate_new_ui(
                        egui::UiBuilder::new()
                            .max_rect(bar_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            if let Some(ref logo) = self.logo_texture {
                                ui.image((logo.id(), Vec2::splat(30.0)));
                            }
                            ui.label(
                                RichText::new(t(lang, TextKey::AppTitle))
                                    .size(17.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                        },
                    );

                    // Center: Borderless, container-less taller tab buttons centered across the header
                    let est_tabs_w = 680.0_f32.min((bar_rect.width() - 320.0).max(200.0));
                    let center_rect = Rect::from_center_size(
                        bar_rect.center(),
                        Vec2::new(est_tabs_w, bar_rect.height()),
                    );
                    ui.allocate_new_ui(
                        egui::UiBuilder::new()
                            .max_rect(center_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for (tab, key, icon_kind) in tabs {
                                let active = self.active_tab == tab;
                                let fill = if active {
                                    ACCENT_PRIMARY
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let text_color = if active {
                                    Color32::WHITE
                                } else {
                                    TEXT_SECONDARY
                                };
                                let label = RichText::new(t(lang, key))
                                    .size(14.5)
                                    .color(text_color)
                                    .strong();
                                let btn = if let Some(tex) = self.icons.get(ctx, icon_kind, active)
                                {
                                    egui::Button::image_and_text(
                                        ImageSource::from((tex.id(), Vec2::splat(16.0))),
                                        label,
                                    )
                                } else {
                                    egui::Button::new(label)
                                }
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .fill(fill)
                                .stroke(Stroke::NONE)
                                .rounding(Rounding::same(CORNER_RADIUS))
                                .min_size(Vec2::new(0.0, 40.0));
                                if ui.add(btn).clicked() {
                                    self.active_tab = tab;
                                }
                            }
                        },
                    );

                    // Right: Language selector
                    ui.allocate_new_ui(
                        egui::UiBuilder::new()
                            .max_rect(bar_rect)
                            .layout(Layout::right_to_left(Align::Center)),
                        |ui| {
                            let prev_lang = self.language;
                            egui::ComboBox::from_id_salt("lang_selector")
                                .selected_text(match self.language {
                                    Language::En => "English",
                                    Language::It => "Italiano",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut self.language,
                                        Language::En,
                                        "English",
                                    );
                                    ui.selectable_value(
                                        &mut self.language,
                                        Language::It,
                                        "Italiano",
                                    );
                                });
                            if self.language != prev_lang {
                                self.save_settings_if_enabled();
                            }
                        },
                    );
                }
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
        let folder_icon = self.icons.get(ctx, IconKind::Folder, false);
        let filter_icon = self.icons.get(ctx, IconKind::Filter, true);
        let copy_icon = self.icons.get(ctx, IconKind::Copy, true);
        let cancel_icon = self.icons.get(ctx, IconKind::Cancel, true);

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

        let screen_rect = ctx.screen_rect();
        let compact_sidebar = is_compact_sidebar(screen_rect.width());

        if !compact_sidebar {
            egui::SidePanel::left("hero_left")
                .exact_width(360.0)
                .resizable(false)
                .frame(transparent_panel_frame().inner_margin(Margin {
                    left: 16.0,
                    right: 6.0,
                    top: 4.0,
                    bottom: 16.0,
                }))
                .show_separator_line(false)
                .show(ctx, |ui| {
                    let sidebar_rect = ui.available_rect_before_wrap();
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if ui.rect_contains_pointer(sidebar_rect) {
                                let dy = ui.input(|i| i.smooth_scroll_delta.y);
                                if dy.abs() > 0.0 {
                                    ui.scroll_with_delta(Vec2::new(0.0, dy * 1.2));
                                }
                            }
                            let content_w = (ui.available_width() - 14.0).max(240.0);
                            ui.set_max_width(content_w);
                            ui.set_width(content_w);
                            self.render_hero_filter_cards(
                                ui,
                                folder_icon.as_ref(),
                                filter_icon.as_ref(),
                                cancel_icon.as_ref(),
                            );
                        });
                });
        }

        // Right Workspace: optional compact filter drawer + floating summary bar + gallery + pagination
        egui::CentralPanel::default()
            .frame(transparent_panel_frame().inner_margin(Margin {
                left: if compact_sidebar { 16.0 } else { 9.0 },
                right: 16.0,
                top: 4.0,
                bottom: 16.0,
            }))
            .show(ctx, |ui| {
                if compact_sidebar {
                    if compact_drawer_toggle_button(
                        ui,
                        t(lang, TextKey::ToggleFilters),
                        filter_icon.as_ref(),
                        self.compact_filters_open,
                    ) {
                        self.compact_filters_open = !self.compact_filters_open;
                    }
                    ui.add_space(8.0);
                    if self.compact_filters_open {
                        let drawer_max_h = (screen_rect.height() * 0.45).max(180.0);
                        egui::ScrollArea::vertical()
                            .id_salt("hero_compact_filters_scroll")
                            .max_height(drawer_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let content_w = (ui.available_width() - 14.0).max(220.0);
                                ui.set_max_width(content_w);
                                ui.set_width(content_w);
                                self.render_hero_filter_cards(
                                    ui,
                                    folder_icon.as_ref(),
                                    filter_icon.as_ref(),
                                    cancel_icon.as_ref(),
                                );
                            });
                        ui.add_space(10.0);
                    }
                }

                let compact_summary = ui.available_width() < COMPACT_SUMMARY_BREAKPOINT;
                card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if compact_summary {
                        ui.horizontal_wrapped(|ui| {
                            self.render_hero_summary_counts(ui, lang);
                        });
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            self.render_hero_summary_actions(ui, lang, copy_icon.as_ref());
                        });
                    } else {
                        ui.horizontal(|ui| {
                            self.render_hero_summary_counts(ui, lang);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                self.render_hero_summary_actions(ui, lang, copy_icon.as_ref());
                            });
                        });
                    }
                });
                ui.add_space(12.0);

                let total_pages = (self.hero.total_filtered.div_ceil(self.hero.page_size)).max(1);
                let gallery_h = (ui.available_height() - 48.0).max(100.0);
                let gallery_w = ui.available_width();

                if self.hero.page_photos.is_empty() {
                    // Full-height empty state card with centered larger message only (no repeated logo/title)
                    Frame::none()
                        .fill(CARD_BG)
                        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                        .rounding(Rounding::same(CORNER_RADIUS))
                        .show(ui, |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(gallery_w, gallery_h),
                                Layout::centered_and_justified(egui::Direction::TopDown),
                                |ui| {
                                    ui.label(
                                        RichText::new(t(lang, TextKey::NoFolderSelected))
                                            .size(20.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                },
                            );
                        });
                } else {
                    ui.allocate_ui_with_layout(
                        Vec2::new(gallery_w, gallery_h),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            let spacing = 14.0_f32;
                            let scrollbar_gutter = 14.0_f32;
                            let usable_w = (gallery_w - scrollbar_gutter).max(180.0);
                            let cols = compute_gallery_columns(usable_w);
                            let card_w = ((usable_w - spacing * (cols as f32 - 1.0)) / cols as f32)
                                .max(140.0);
                            let img_w = (card_w - 16.0).max(100.0);

                            let mut clicked_photo: Option<usize> = None;
                            let gallery_rect = ui.available_rect_before_wrap();
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                if ui.rect_contains_pointer(gallery_rect) {
                                    let dy = ui.input(|i| i.smooth_scroll_delta.y);
                                    if dy.abs() > 0.0 {
                                        ui.scroll_with_delta(Vec2::new(0.0, dy * 2.2));
                                    }
                                }
                                egui::Grid::new("hero_thumb_grid")
                                    .spacing([spacing, spacing])
                                    .show(ui, |ui| {
                                        for (idx, photo) in self.hero.page_photos.iter().enumerate()
                                        {
                                            let card_resp = Frame::none()
                                                .fill(CARD_BG)
                                                .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                                                .rounding(Rounding::same(CORNER_RADIUS))
                                                .inner_margin(Margin::same(8.0))
                                                .show(ui, |ui| {
                                                    ui.set_width(img_w);
                                                    ui.vertical(|ui| {
                                                        if let Some(Some(tex)) =
                                                            self.hero.page_textures.get(idx)
                                                        {
                                                            let sz = tex.size_vec2();
                                                            let aspect = sz.y / sz.x.max(1.0);
                                                            let img_h = (img_w * aspect).max(90.0);
                                                            let img_resp = ui.add(
                                                                egui::Image::new((
                                                                    tex.id(),
                                                                    Vec2::new(img_w, img_h),
                                                                ))
                                                                .sense(Sense::click()),
                                                            );
                                                            if img_resp.clicked() {
                                                                clicked_photo = Some(idx);
                                                            }
                                                        }
                                                        ui.add_space(4.0);
                                                        ui.label(
                                                            RichText::new(&photo.filename)
                                                                .size(13.0)
                                                                .strong(),
                                                        );
                                                        ui.label(
                                                            RichText::new(&photo.date_taken)
                                                                .size(12.0)
                                                                .color(TEXT_SECONDARY),
                                                        );
                                                    });
                                                })
                                                .response
                                                .interact(Sense::click());
                                            if card_resp.clicked() {
                                                clicked_photo = Some(idx);
                                            }
                                            if (idx + 1).is_multiple_of(cols) {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                            if let Some(idx) = clicked_photo {
                                self.open_lightbox_at(idx);
                            }
                        },
                    );
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let bar_w = ui.available_width();
                    let pad = ((bar_w - 300.0) * 0.5).max(0.0);
                    ui.add_space(pad);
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
                    ui.label(
                        RichText::new(format!(
                            "{} {} / {}",
                            t(lang, TextKey::PageLabel),
                            self.hero.current_page + 1,
                            total_pages
                        ))
                        .size(14.0)
                        .color(TEXT_SECONDARY)
                        .strong(),
                    );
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
                });
            });

        self.render_lightbox_modal(ctx);
    }

    fn render_hero_summary_counts(&mut self, ui: &mut egui::Ui, lang: Language) {
        ui.label(
            RichText::new(format!("{}", self.hero.total_filtered))
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!(
                "/ {} {}",
                self.hero.total_indexed,
                t(lang, TextKey::ShowingCount)
            ))
            .size(14.0)
            .color(TEXT_SECONDARY),
        );

        if self.hero.excluded_count > 0 {
            ui.add_space(10.0);
            ui.label(
                RichText::new(format!(
                    "({} {})",
                    self.hero.excluded_count,
                    t(lang, TextKey::ExcludedLabel)
                ))
                .size(13.0)
                .color(DANGER_PRIMARY),
            );
            if ui.button(t(lang, TextKey::ResetExclusions)).clicked() {
                if let Some(ref dir) = self.hero.source_dir {
                    if let Ok(engine) = HeroSelectEngine::new(dir) {
                        let _ = engine.reset_all_exclusions();
                        self.hero.excluded_count = 0;
                        self.load_hero_page();
                    }
                }
            }
        }
    }

    fn render_hero_summary_actions(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        copy_icon: Option<&TextureHandle>,
    ) {
        let can_copy =
            !self.hero.busy && self.hero.total_filtered > 0 && self.hero.dest_dir.is_some();
        if success_button(
            ui,
            t(lang, TextKey::CopyFilteredPhotos),
            copy_icon,
            can_copy,
        ) {
            self.start_hero_copy();
        }

        ui.add_space(8.0);
        let can_send = !self.hero.busy && self.hero.total_filtered > 0;
        ui.add_enabled_ui(can_send, |ui| {
            ui.menu_button(
                RichText::new(t(lang, TextKey::SendTo))
                    .size(13.5)
                    .strong()
                    .color(Color32::WHITE),
                |ui| {
                    if ui.button(t(lang, TextKey::TabTimeStamper)).clicked() {
                        self.send_hero_to_time_stamper();
                        ui.close_menu();
                    }
                    if ui.button(t(lang, TextKey::TabSequenceBuilder)).clicked() {
                        self.send_hero_to_sequence_builder();
                        ui.close_menu();
                    }
                    if ui.button(t(lang, TextKey::TabQuickTimelapse)).clicked() {
                        self.send_hero_to_quick_timelapse();
                        ui.close_menu();
                    }
                },
            );
        });
    }

    fn render_hero_filter_cards(
        &mut self,
        ui: &mut egui::Ui,
        folder_icon: Option<&TextureHandle>,
        filter_icon: Option<&TextureHandle>,
        cancel_icon: Option<&TextureHandle>,
    ) {
        let lang = self.language;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, t(lang, TextKey::FilterConfigTitle), None);

            if folder_picker_button(
                ui,
                t(lang, TextKey::SelectSource),
                self.hero.source_dir.as_ref(),
                t(lang, TextKey::NoFolderSelected),
                folder_icon,
                !self.hero.busy,
            ) {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.start_hero_scan(dir);
                }
            }

            if folder_picker_button(
                ui,
                t(lang, TextKey::SelectDestination),
                self.hero.dest_dir.as_ref(),
                t(lang, TextKey::NoFolderSelected),
                folder_icon,
                true,
            ) {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.hero.dest_dir = Some(dir);
                }
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, TextKey::FastNasMode))
                        .size(12.5)
                        .color(TEXT_SECONDARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    toggle_switch(ui, &mut self.hero.fast_nas_mode);
                });
            });
        });

        ui.add_space(10.0);

        // Card 2: Schedule
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, t(lang, TextKey::DateRangeLabel), None);

            ui.columns(2, |cols| {
                styled_text_edit(&mut cols[0], &mut self.hero.start_date);
                styled_text_edit(&mut cols[1], &mut self.hero.end_date);
            });

            ui.label(
                RichText::new(t(lang, TextKey::TimeRangeLabel))
                    .size(12.5)
                    .color(TEXT_SECONDARY),
            );
            ui.columns(2, |cols| {
                styled_text_edit(&mut cols[0], &mut self.hero.start_time);
                styled_text_edit(&mut cols[1], &mut self.hero.end_time);
            });

            ui.label(
                RichText::new(t(lang, TextKey::WeekdaysLabel))
                    .size(12.5)
                    .color(TEXT_SECONDARY),
            );
            let day_keys = [
                TextKey::Mon,
                TextKey::Tue,
                TextKey::Wed,
                TextKey::Thu,
                TextKey::Fri,
                TextKey::Sat,
                TextKey::Sun,
            ];
            ui.columns(7, |cols| {
                for (i, key) in day_keys.iter().enumerate() {
                    let on = self.hero.days_enabled[i];
                    let lbl = t(lang, *key);
                    let short: String = lbl.chars().take(1).collect();
                    let btn =
                        egui::Button::new(RichText::new(short).size(12.5).strong().color(if on {
                            Color32::WHITE
                        } else {
                            TEXT_SECONDARY
                        }))
                        .fill(if on { ACCENT_PRIMARY } else { INPUT_BG })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if on { ACCENT_PRIMARY } else { INPUT_BORDER },
                        ))
                        .rounding(Rounding::same(CORNER_RADIUS));
                    if cols[i]
                        .add_sized([cols[i].available_width(), 28.0], btn)
                        .clicked()
                    {
                        self.hero.days_enabled[i] = !on;
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Card 3: Exposure (EV100)
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let ev_badge = self
                .hero
                .detected_ev
                .map(|(lo, hi)| format!("{lo:.1} – {hi:.1} EV"));
            section_title(ui, t(lang, TextKey::EvFilterTitle), ev_badge.as_deref());

            if let Some(ref hist) = self.hero.ev_histogram {
                let lo = self.hero.min_ev.trim().parse::<f64>().unwrap_or(-100.0);
                let hi = self.hero.max_ev.trim().parse::<f64>().unwrap_or(100.0);
                draw_histogram(ui, hist, lo, hi);
            } else {
                let (bar_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                ui.painter().rect_filled(bar_rect, 3.0, INPUT_BG);
                let fill_rect = Rect::from_min_max(
                    Pos2::new(bar_rect.min.x + bar_rect.width() * 0.15, bar_rect.min.y),
                    Pos2::new(bar_rect.min.x + bar_rect.width() * 0.85, bar_rect.max.y),
                );
                ui.painter().rect_filled(fill_rect, 3.0, ACCENT_PRIMARY);
            }

            ui.columns(2, |cols| {
                styled_text_edit(&mut cols[0], &mut self.hero.min_ev);
                styled_text_edit(&mut cols[1], &mut self.hero.max_ev);
            });
        });

        ui.add_space(10.0);

        // Card 4: Quality Control
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (mean, rec) = self.hero.sharpness_stats;
            let rec_badge = if rec > 0.0 {
                Some(format!("Rec: {rec:.1}"))
            } else {
                None
            };
            section_title(
                ui,
                t(lang, TextKey::QualityControlTitle),
                rec_badge.as_deref(),
            );

            ui.horizontal(|ui| {
                ui.label(t(lang, TextKey::ExcludeBlurCheckbox));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    toggle_switch(ui, &mut self.hero.exclude_blur);
                });
            });

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t(lang, TextKey::SharpnessThreshold))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.hero.sharpness_threshold)
                            .margin(Margin::symmetric(8.0, 6.0))
                            .desired_width(80.0),
                    );
                });
            });
            if let Some(ref hist) = self.hero.sharpness_histogram {
                let thresh = if self.hero.exclude_blur {
                    self.hero
                        .sharpness_threshold
                        .trim()
                        .parse::<f64>()
                        .unwrap_or(0.0)
                } else {
                    f64::NEG_INFINITY
                };
                draw_histogram(ui, hist, thresh, f64::INFINITY);
            }
            if mean > 0.0 {
                ui.label(
                    RichText::new(format!(
                        "{} {mean:.1} / {rec:.1}",
                        t(lang, TextKey::DatasetSharpnessInfo)
                    ))
                    .size(12.0)
                    .color(TEXT_MUTED),
                );
            }
        });

        ui.add_space(10.0);

        // Presets Card
        let mut apply_preset_opt: Option<FilterPreset> = None;
        let mut save_preset_clicked = false;
        let mut delete_preset_name: Option<String> = None;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, t(lang, TextKey::FilterPresets), None);

            if !self.settings.presets.is_empty() {
                let sel_label = self
                    .hero
                    .selected_preset
                    .as_deref()
                    .unwrap_or("--")
                    .to_string();
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(ref cur) = self.hero.selected_preset {
                            if ui
                                .add_sized(
                                    [68.0, 32.0],
                                    egui::Button::new(t(lang, TextKey::DeletePreset)),
                                )
                                .clicked()
                            {
                                delete_preset_name = Some(cur.clone());
                            }
                        }
                        let combo_w = ui.available_width().max(80.0);
                        egui::ComboBox::from_id_salt("preset_selector")
                            .width(combo_w)
                            .selected_text(&sel_label)
                            .show_ui(ui, |ui| {
                                for preset in &self.settings.presets {
                                    if ui
                                        .selectable_label(
                                            self.hero.selected_preset.as_deref()
                                                == Some(preset.name.as_str()),
                                            &preset.name,
                                        )
                                        .clicked()
                                    {
                                        self.hero.selected_preset = Some(preset.name.clone());
                                        apply_preset_opt = Some(preset.clone());
                                    }
                                }
                            });
                    });
                });
            }

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_sized(
                            [68.0, 32.0],
                            egui::Button::new(t(lang, TextKey::SavePreset)),
                        )
                        .clicked()
                    {
                        save_preset_clicked = true;
                    }
                    let edit_w = ui.available_width().max(80.0);
                    ui.add_sized(
                        [edit_w, 32.0],
                        egui::TextEdit::singleline(&mut self.hero.preset_name_input)
                            .margin(Margin::symmetric(10.0, 7.0))
                            .vertical_align(Align::Center)
                            .hint_text(t(lang, TextKey::PresetNamePlaceholder)),
                    );
                });
            });
        });

        if let Some(p) = apply_preset_opt {
            self.hero.start_time = p.start_time;
            self.hero.end_time = p.end_time;
            self.hero.days_enabled = [false; 7];
            for d in p.allowed_days {
                if (d as usize) < 7 {
                    self.hero.days_enabled[d as usize] = true;
                }
            }
            self.hero.min_ev = format!("{}", p.min_ev);
            self.hero.max_ev = format!("{}", p.max_ev);
            self.hero.exclude_blur = p.exclude_blur;
            self.hero.sharpness_threshold = format!("{}", p.sharpness_threshold);
        }
        if let Some(name) = delete_preset_name {
            self.settings.delete_preset(&name);
            self.hero.selected_preset = None;
            self.save_settings_if_enabled();
        }
        if save_preset_clicked {
            if let Ok(crit) = self.build_hero_criteria() {
                let preset = FilterPreset {
                    name: self.hero.preset_name_input.clone(),
                    start_time: crit.start_time,
                    end_time: crit.end_time,
                    allowed_days: crit.allowed_days,
                    min_ev: crit.min_ev,
                    max_ev: crit.max_ev,
                    exclude_blur: crit.exclude_blur,
                    sharpness_threshold: crit.sharpness_threshold,
                };
                if self.settings.upsert_preset(preset).is_ok() {
                    self.hero.selected_preset =
                        Some(self.hero.preset_name_input.trim().to_string());
                    self.hero.preset_name_input.clear();
                    self.save_settings_if_enabled();
                }
            }
        }

        ui.add_space(10.0);

        // Card 5: Bottom Action & Progress Card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.hero.busy {
                if danger_button(ui, t(lang, TextKey::Cancel), cancel_icon) {
                    self.hero.cancel_flag.store(true, Ordering::Relaxed);
                    self.hero.status_text = t(lang, TextKey::Cancelling).to_string();
                }
            } else if primary_button(ui, t(lang, TextKey::ApplyFilters), filter_icon, true) {
                self.apply_hero_filters();
            }

            ui.add(
                egui::ProgressBar::new(self.hero.progress)
                    .desired_height(6.0)
                    .fill(ACCENT_PRIMARY),
            );
            let status = if self.hero.status_text.is_empty() {
                t(lang, TextKey::Ready)
            } else {
                &self.hero.status_text
            };
            ui.label(RichText::new(status).size(12.5).color(TEXT_SECONDARY));
            if let Some(ref err) = self.hero.error_text {
                ui.colored_label(DANGER_PRIMARY, err);
            }
        });
    }

    fn render_lightbox_modal(&mut self, ctx: &egui::Context) {
        if self.hero.lightbox_index.is_none() {
            return;
        }

        // Keyboard shortcuts (handled before texture load & render so there is no 1-frame flicker)
        let (key_esc, key_left, key_right, key_excl) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::X),
            )
        });
        if key_esc {
            self.close_lightbox();
            return;
        }
        if key_left {
            self.lightbox_prev();
        } else if key_right {
            self.lightbox_next();
        } else if key_excl {
            self.toggle_lightbox_exclude();
        }

        let Some(idx) = self.hero.lightbox_index else {
            return;
        };
        if idx >= self.hero.page_photos.len() {
            self.close_lightbox();
            return;
        }

        // Load single high-res preview texture on demand
        if self.hero.lightbox_dirty {
            self.hero.lightbox_texture = None;
            if let Some(ref dir) = self.hero.source_dir {
                let path = dir.join(&self.hero.page_photos[idx].filename);
                if let Ok(img) = image::open(&path) {
                    let resized = img.thumbnail(1600, 1080).to_rgba8();
                    let size = [resized.width() as usize, resized.height() as usize];
                    let color_img = ColorImage::from_rgba_unmultiplied(size, &resized);
                    self.hero.lightbox_texture = Some(ctx.load_texture(
                        "lightbox_preview",
                        color_img,
                        TextureOptions::LINEAR,
                    ));
                }
            }
            self.hero.lightbox_dirty = false;
        }

        let lang = self.language;
        let screen = ctx.screen_rect();

        // Dark backdrop
        egui::Area::new(egui::Id::new("lightbox_backdrop"))
            .fixed_pos(screen.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 10, 14, 215),
                );
                let modal_size = Vec2::new(
                    (screen.width() * 0.88).max(320.0),
                    (screen.height() * 0.88).max(260.0),
                );
                let modal_rect = Rect::from_center_size(screen.center(), modal_size);
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(modal_rect), |ui| {
                    card_frame().show(ui, |ui| {
                        ui.set_min_size(modal_size - Vec2::splat(28.0));

                        // Top action bar
                        ui.horizontal(|ui| {
                            if let Some(ref meta) = self.hero.lightbox_meta {
                                ui.label(
                                    RichText::new(&meta.filename)
                                        .size(16.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.label(
                                    RichText::new(&meta.date_taken)
                                        .size(13.5)
                                        .color(TEXT_SECONDARY),
                                );
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(t(lang, TextKey::Close)).clicked() {
                                    self.close_lightbox();
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(t(lang, TextKey::ExcludeFrame))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        )
                                        .fill(DANGER_PRIMARY)
                                        .stroke(Stroke::NONE)
                                        .rounding(Rounding::same(CORNER_RADIUS)),
                                    )
                                    .clicked()
                                {
                                    self.toggle_lightbox_exclude();
                                }
                            });
                        });

                        ui.add_space(8.0);

                        // Preview image area
                        let img_area_h = (ui.available_height() - 48.0).max(120.0);
                        let img_area_w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            Vec2::new(img_area_w, img_area_h),
                            Layout::centered_and_justified(egui::Direction::TopDown),
                            |ui| {
                                if let Some(ref tex) = self.hero.lightbox_texture {
                                    let sz = tex.size_vec2();
                                    let fitted =
                                        fit_preview_size(sz.x, sz.y, img_area_w, img_area_h);
                                    ui.image((tex.id(), fitted));
                                }
                            },
                        );

                        ui.add_space(6.0);

                        // Bottom EXIF HUD + Prev/Next navigation
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(idx > 0, egui::Button::new(t(lang, TextKey::PrevPage)))
                                .clicked()
                            {
                                self.lightbox_prev();
                            }
                            if ui
                                .add_enabled(
                                    idx + 1 < self.hero.page_photos.len(),
                                    egui::Button::new(t(lang, TextKey::NextPage)),
                                )
                                .clicked()
                            {
                                self.lightbox_next();
                            }

                            if let Some(ref meta) = self.hero.lightbox_meta {
                                ui.add_space(12.0);
                                let iso_s = meta
                                    .iso
                                    .map(|v| format!("ISO {v}"))
                                    .unwrap_or_else(|| "ISO --".into());
                                let ap_s = meta
                                    .aperture
                                    .map(|v| format!("f/{v:.1}"))
                                    .unwrap_or_else(|| "f/--".into());
                                let sh_s = meta
                                    .shutter
                                    .map(|v| {
                                        if v > 0.0 && v < 1.0 {
                                            format!("1/{:.0}s", 1.0 / v)
                                        } else {
                                            format!("{v:.2}s")
                                        }
                                    })
                                    .unwrap_or_else(|| "--s".into());
                                let ev_s = meta
                                    .ev100
                                    .map(|v| format!("EV {v:.2}"))
                                    .unwrap_or_else(|| "EV --".into());
                                ui.label(
                                    RichText::new(format!(
                                        "{iso_s}  ·  {ap_s}  ·  {sh_s}  ·  {ev_s}  ·  Sharpness {:.1}",
                                        meta.sharpness_score
                                    ))
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                                );
                            }
                        });
                    });
                });
            });
    }

    fn render_stamper_config_cards(
        &mut self,
        ui: &mut egui::Ui,
        folder_icon: Option<&TextureHandle>,
        play_icon: Option<&TextureHandle>,
        cancel_icon: Option<&TextureHandle>,
    ) {
        let lang = self.language;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            section_title(ui, t(lang, TextKey::TimeStamperTitle), None);

            if folder_picker_button(
                ui,
                t(lang, TextKey::SelectInputFolder),
                self.stamper.input_dir.as_ref(),
                t(lang, TextKey::NoFolderSelected),
                folder_icon,
                !self.stamper.busy,
            ) {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.load_stamper_preview(&dir);
                    self.stamper.input_dir = Some(dir);
                    self.stamper.filtered_files = None;
                }
            }

            if let Some(count) = self.stamper.filtered_files.as_ref().map(Vec::len) {
                if filtered_selection_banner(ui, lang, count) {
                    self.stamper.filtered_files = None;
                }
            }

            if folder_picker_button(
                ui,
                t(lang, TextKey::SelectOutputFolder),
                self.stamper.output_dir.as_ref(),
                t(lang, TextKey::NoFolderSelected),
                folder_icon,
                !self.stamper.busy,
            ) {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.stamper.output_dir = Some(dir);
                }
            }
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let pos_badge = format!(
                "X: {:.0}%  Y: {:.0}%",
                self.stamper.x_pct * 100.0,
                self.stamper.y_pct * 100.0
            );
            section_title(ui, t(lang, TextKey::PositionLabel), Some(&pos_badge));
            ui.label(
                RichText::new(t(lang, TextKey::DragHint))
                    .size(13.0)
                    .color(TEXT_SECONDARY),
            );
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.stamper.busy {
                if danger_button(ui, t(lang, TextKey::Cancel), cancel_icon) {
                    self.stamper.cancel_flag.store(true, Ordering::Relaxed);
                    self.stamper.status_text = t(lang, TextKey::Cancelling).to_string();
                }
            } else if primary_button(ui, t(lang, TextKey::StartWatermark), play_icon, true) {
                self.start_time_stamper();
            }

            ui.add(
                egui::ProgressBar::new(self.stamper.progress)
                    .desired_height(6.0)
                    .fill(ACCENT_PRIMARY),
            );
            let status = if self.stamper.status_text.is_empty() {
                t(lang, TextKey::Ready)
            } else {
                &self.stamper.status_text
            };
            ui.label(RichText::new(status).size(12.5).color(TEXT_SECONDARY));
            if let Some(ref err) = self.stamper.error_text {
                ui.colored_label(DANGER_PRIMARY, err);
            }
        });
    }

    fn render_time_stamper_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        let folder_icon = self.icons.get(ctx, IconKind::Folder, false);
        let play_icon = self.icons.get(ctx, IconKind::Play, true);
        let cancel_icon = self.icons.get(ctx, IconKind::Cancel, true);

        if self.stamper.preview_dirty {
            self.stamper.preview_texture = self.stamper.preview_image_bytes.as_ref().map(|img| {
                ctx.load_texture("stamper_preview", img.clone(), TextureOptions::LINEAR)
            });
            self.stamper.preview_dirty = false;
        }

        let screen_rect = ctx.screen_rect();
        let compact_sidebar = is_compact_sidebar(screen_rect.width());

        if !compact_sidebar {
            egui::SidePanel::left("stamper_left")
                .exact_width(350.0)
                .resizable(false)
                .frame(transparent_panel_frame().inner_margin(Margin {
                    left: 18.0,
                    right: 9.0,
                    top: 4.0,
                    bottom: 16.0,
                }))
                .show_separator_line(false)
                .show(ctx, |ui| {
                    self.render_stamper_config_cards(
                        ui,
                        folder_icon.as_ref(),
                        play_icon.as_ref(),
                        cancel_icon.as_ref(),
                    );
                });
        }

        egui::CentralPanel::default()
            .frame(transparent_panel_frame().inner_margin(Margin {
                left: if compact_sidebar { 16.0 } else { 9.0 },
                right: 16.0,
                top: 4.0,
                bottom: 16.0,
            }))
            .show(ctx, |ui| {
                if compact_sidebar {
                    let stamper_filter_icon = self.icons.get(ctx, IconKind::Filter, true);
                    if compact_drawer_toggle_button(
                        ui,
                        t(lang, TextKey::ToggleFilters),
                        stamper_filter_icon.as_ref(),
                        self.compact_filters_open,
                    ) {
                        self.compact_filters_open = !self.compact_filters_open;
                    }
                    ui.add_space(8.0);
                    if self.compact_filters_open {
                        let drawer_max_h = (screen_rect.height() * 0.45).max(180.0);
                        egui::ScrollArea::vertical()
                            .id_salt("stamper_compact_filters_scroll")
                            .max_height(drawer_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let content_w = (ui.available_width() - 14.0).max(220.0);
                                ui.set_max_width(content_w);
                                ui.set_width(content_w);
                                self.render_stamper_config_cards(
                                    ui,
                                    folder_icon.as_ref(),
                                    play_icon.as_ref(),
                                    cancel_icon.as_ref(),
                                );
                            });
                        ui.add_space(10.0);
                    }
                }
                card_frame().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        let avail = ui.available_size();
                        let preview_size = self
                            .stamper
                            .preview_texture
                            .as_ref()
                            .map(|tex| {
                                let sz = tex.size_vec2();
                                fit_preview_size(sz.x, sz.y, avail.x, avail.y)
                            })
                            .unwrap_or_else(|| fit_preview_size(16.0, 10.0, avail.x, avail.y));
                        let preview_size =
                            Vec2::new(preview_size.x.max(160.0), preview_size.y.max(100.0));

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
                            painter.rect_filled(rect, CORNER_RADIUS, INPUT_BG);
                            painter.text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                t(lang, TextKey::PreviewUnavailable),
                                egui::FontId::proportional(16.0),
                                TEXT_SECONDARY,
                            );
                        }

                        let preview_font_px = (rect.height() * 0.045).max(12.0);
                        let sample_text = "2025/06/15\n14:30:05";
                        let font_id = egui::FontId::proportional(preview_font_px);
                        let text_galley = painter.layout_no_wrap(
                            sample_text.to_string(),
                            font_id,
                            Color32::from_rgb(255, 70, 70),
                        );
                        let pad = Vec2::new(6.0, 4.0);
                        let box_size = text_galley.size() + pad * 2.0;
                        let box_x = rect.min.x
                            + (self.stamper.x_pct * (rect.width() - box_size.x)).max(0.0);
                        let box_y = rect.min.y
                            + (self.stamper.y_pct * (rect.height() - box_size.y)).max(0.0);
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

                        painter.rect_filled(
                            box_rect,
                            4.0,
                            Color32::from_rgba_unmultiplied(0, 0, 0, 95),
                        );
                        painter.rect_stroke(box_rect, 4.0, Stroke::new(2.0_f32, DANGER_PRIMARY));
                        painter.galley(
                            box_rect.min + pad,
                            text_galley,
                            Color32::from_rgb(255, 70, 70),
                        );
                    });
                });
            });
    }

    fn render_sequence_builder_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        let folder_icon = self.icons.get(ctx, IconKind::Folder, false);
        let play_icon = self.icons.get(ctx, IconKind::Play, true);
        let cancel_icon = self.icons.get(ctx, IconKind::Cancel, true);

        egui::CentralPanel::default()
            .frame(transparent_panel_frame().inner_margin(Margin::same(24.0)))
            .show(ctx, |ui| {
                centered_studio_card(ui, |ui| {
                    ui.label(
                        RichText::new(t(lang, TextKey::SequenceBuilderTitle))
                            .size(20.0)
                            .strong(),
                    );
                    ui.add_space(8.0);

                    if folder_picker_button(
                        ui,
                        t(lang, TextKey::SelectInputFolder),
                        self.sequence.input_dir.as_ref(),
                        t(lang, TextKey::NoFolderSelected),
                        folder_icon.as_ref(),
                        !self.sequence.busy,
                    ) {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.sequence.input_dir = Some(dir);
                            self.sequence.filtered_files = None;
                        }
                    }

                    if let Some(count) = self.sequence.filtered_files.as_ref().map(Vec::len) {
                        if filtered_selection_banner(ui, lang, count) {
                            self.sequence.filtered_files = None;
                        }
                    }

                    if !self.sequence.in_place
                        && folder_picker_button(
                            ui,
                            t(lang, TextKey::SelectOutputFolder),
                            self.sequence.output_dir.as_ref(),
                            t(lang, TextKey::NoFolderSelected),
                            folder_icon.as_ref(),
                            !self.sequence.busy,
                        )
                    {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.sequence.output_dir = Some(dir);
                        }
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(t(lang, TextKey::InPlaceCheckbox));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            toggle_switch(ui, &mut self.sequence.in_place);
                        });
                    });

                    ui.add_space(4.0);
                    let preview_prefix = if self.sequence.prefix.trim().is_empty() {
                        "timelapse"
                    } else {
                        self.sequence.prefix.trim()
                    };
                    ui.label(
                        RichText::new(format!(
                            "{}  ({preview_prefix}_000001.jpg)",
                            t(lang, TextKey::FilePrefixLabel)
                        ))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                    );
                    styled_text_edit(ui, &mut self.sequence.prefix);

                    ui.add_space(8.0);
                    ui.add(
                        egui::ProgressBar::new(self.sequence.progress)
                            .desired_height(6.0)
                            .fill(ACCENT_PRIMARY),
                    );
                    let status = if self.sequence.status_text.is_empty() {
                        t(lang, TextKey::Ready)
                    } else {
                        &self.sequence.status_text
                    };
                    ui.label(RichText::new(status).size(13.0).color(TEXT_SECONDARY));
                    if let Some(ref err) = self.sequence.error_text {
                        ui.colored_label(DANGER_PRIMARY, err);
                    }

                    ui.add_space(6.0);
                    if self.sequence.busy {
                        if danger_button(ui, t(lang, TextKey::Cancel), cancel_icon.as_ref()) {
                            self.sequence.cancel_flag.store(true, Ordering::Relaxed);
                            self.sequence.status_text = t(lang, TextKey::Cancelling).to_string();
                        }
                    } else if primary_button(
                        ui,
                        t(lang, TextKey::StartSequenceExport),
                        play_icon.as_ref(),
                        true,
                    ) {
                        self.start_sequence_builder();
                    }
                });
            });
    }

    fn render_quick_timelapse_tab(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        let folder_icon = self.icons.get(ctx, IconKind::Folder, false);
        let video_icon = self.icons.get(ctx, IconKind::Video, false);
        let play_icon = self.icons.get(ctx, IconKind::Play, true);
        let cancel_icon = self.icons.get(ctx, IconKind::Cancel, true);

        egui::CentralPanel::default()
            .frame(transparent_panel_frame().inner_margin(Margin::same(24.0)))
            .show(ctx, |ui| {
                centered_studio_card(ui, |ui| {
                    ui.label(
                        RichText::new(t(lang, TextKey::QuickTimelapseTitle))
                            .size(20.0)
                            .strong(),
                    );
                    ui.add_space(8.0);

                    if folder_picker_button(
                        ui,
                        t(lang, TextKey::SelectSource),
                        self.timelapse.source_dir.as_ref(),
                        t(lang, TextKey::NoFolderSelected),
                        folder_icon.as_ref(),
                        !self.timelapse.busy,
                    ) {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.timelapse.source_dir = Some(dir);
                            self.timelapse.filtered_files = None;
                        }
                    }

                    if let Some(count) = self.timelapse.filtered_files.as_ref().map(Vec::len) {
                        if filtered_selection_banner(ui, lang, count) {
                            self.timelapse.filtered_files = None;
                        }
                    }

                    if folder_picker_button(
                        ui,
                        t(lang, TextKey::ChooseVideoOutput),
                        self.timelapse.output_file.as_ref(),
                        t(lang, TextKey::NoFileSelected),
                        video_icon.as_ref(),
                        !self.timelapse.busy,
                    ) {
                        if let Some(file) = rfd::FileDialog::new()
                            .add_filter("MP4 Video", &["mp4"])
                            .set_file_name("timelapse.mp4")
                            .save_file()
                        {
                            self.timelapse.output_file = Some(file);
                        }
                    }

                    ui.add_space(4.0);
                    ui.columns(2, |cols| {
                        cols[0].label(
                            RichText::new(t(lang, TextKey::DurationSecsLabel))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                        styled_text_edit(&mut cols[0], &mut self.timelapse.duration_secs);

                        cols[1].label(
                            RichText::new(t(lang, TextKey::FpsLabel))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                        egui::ComboBox::from_id_salt("fps_combo")
                            .width(cols[1].available_width())
                            .height(140.0)
                            .selected_text(&self.timelapse.fps)
                            .show_ui(&mut cols[1], |ui| {
                                for v in ["24", "25", "30", "60"] {
                                    ui.selectable_value(&mut self.timelapse.fps, v.to_string(), v);
                                }
                            });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(t(lang, TextKey::AntiFlickerFadeCheckbox));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            toggle_switch(ui, &mut self.timelapse.anti_flicker_fade);
                        });
                    });

                    ui.add_space(8.0);
                    ui.add(
                        egui::ProgressBar::new(self.timelapse.progress)
                            .desired_height(6.0)
                            .fill(ACCENT_PRIMARY),
                    );
                    let status = if self.timelapse.status_text.is_empty() {
                        t(lang, TextKey::Ready)
                    } else {
                        &self.timelapse.status_text
                    };
                    ui.label(RichText::new(status).size(13.0).color(TEXT_SECONDARY));
                    if let Some(ref err) = self.timelapse.error_text {
                        ui.colored_label(DANGER_PRIMARY, err);
                    }

                    ui.add_space(6.0);
                    if self.timelapse.busy {
                        if danger_button(ui, t(lang, TextKey::Cancel), cancel_icon.as_ref()) {
                            self.timelapse.cancel_flag.store(true, Ordering::Relaxed);
                            self.timelapse.status_text = t(lang, TextKey::Cancelling).to_string();
                        }
                    } else if primary_button(
                        ui,
                        t(lang, TextKey::GenerateTimelapse),
                        play_icon.as_ref(),
                        true,
                    ) {
                        self.start_quick_timelapse();
                    }
                });
            });

        if self.timelapse.show_ffmpeg_download_modal {
            let mut open = self.timelapse.show_ffmpeg_download_modal;
            let mut start_download = false;
            let mut close_modal = false;
            egui::Window::new(t(lang, TextKey::FfmpegMissingTitle))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(t(lang, TextKey::FfmpegMissingPrompt));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.button(t(lang, TextKey::Cancel)).clicked() {
                            close_modal = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(
                                    RichText::new(t(lang, TextKey::DownloadFfmpeg))
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .clicked()
                            {
                                start_download = true;
                                close_modal = true;
                            }
                        });
                    });
                });
            self.timelapse.show_ffmpeg_download_modal = open && !close_modal;
            if start_download {
                self.start_ffmpeg_download();
            }
        }
    }

    fn start_ffmpeg_download(&mut self) {
        if self.timelapse.busy {
            return;
        }
        let url = ffmpeg_release_download_url(env!("CARGO_PKG_VERSION"));
        let dest = default_ffmpeg_install_path();
        self.timelapse.error_text = None;
        self.timelapse.progress = 0.0;
        self.timelapse.status_text = t(self.language, TextKey::DownloadingFfmpeg).to_string();
        self.timelapse.busy = true;
        self.timelapse.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.timelapse.cancel_flag);
        let (tx, rx) = mpsc::channel();
        self.timelapse.rx = Some(rx);

        thread::spawn(move || {
            let res = download_ffmpeg_to(&url, &dest, &cancel);
            let _ = tx.send(VideoWorkerMsg::FfmpegDownloadDone(res));
        });
    }
}

fn styled_text_edit(ui: &mut egui::Ui, value: &mut String) {
    ui.add_sized(
        [ui.available_width(), 34.0],
        egui::TextEdit::singleline(value)
            .margin(Margin::symmetric(10.0, 8.0))
            .vertical_align(Align::Center),
    );
}

fn section_title(ui: &mut egui::Ui, title: &str, badge: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title.to_uppercase())
                .size(12.0)
                .strong()
                .color(TEXT_SECONDARY),
        );
        if let Some(b) = badge {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Frame::none()
                    .fill(ACCENT_SOFT)
                    .rounding(Rounding::same(99.0))
                    .inner_margin(Margin::symmetric(8.0, 2.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(b).size(12.0).strong().color(ACCENT_PRIMARY));
                    });
            });
        }
    });
}

fn folder_picker_button(
    ui: &mut egui::Ui,
    label: &str,
    path: Option<&PathBuf>,
    placeholder: &str,
    icon: Option<&TextureHandle>,
    enabled: bool,
) -> bool {
    let display_path = path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| placeholder.to_string());

    let mut clicked = false;
    ui.add_enabled_ui(enabled, |ui| {
        let resp = Frame::none()
            .fill(INPUT_BG)
            .stroke(Stroke::new(1.0_f32, INPUT_BORDER))
            .rounding(Rounding::same(CORNER_RADIUS))
            .inner_margin(Margin::symmetric(11.0, 9.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if let Some(tex) = icon {
                        ui.image((tex.id(), Vec2::splat(18.0)));
                        ui.add_space(4.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(label).size(13.5).strong().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new(display_path)
                                .size(12.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    });
                });
            })
            .response
            .interact(Sense::click());
        if resp.hovered() {
            ui.painter().rect_stroke(
                resp.rect,
                Rounding::same(CORNER_RADIUS),
                Stroke::new(1.0_f32, ACCENT_PRIMARY),
            );
            ui.painter()
                .rect_filled(resp.rect, Rounding::same(CORNER_RADIUS), HOVER_BG);
        }
        clicked = resp.clicked();
    });
    clicked
}

fn primary_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&TextureHandle>,
    enabled: bool,
) -> bool {
    let text = RichText::new(label)
        .size(14.5)
        .strong()
        .color(Color32::WHITE);
    let btn = if let Some(tex) = icon {
        egui::Button::image_and_text(ImageSource::from((tex.id(), Vec2::splat(16.0))), text)
    } else {
        egui::Button::new(text)
    }
    .fill(ACCENT_PRIMARY)
    .stroke(Stroke::NONE)
    .rounding(Rounding::same(CORNER_RADIUS));

    ui.add_enabled_ui(enabled, |ui| {
        ui.add_sized([ui.available_width(), 40.0], btn).clicked()
    })
    .inner
}

fn success_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&TextureHandle>,
    enabled: bool,
) -> bool {
    let text = RichText::new(label)
        .size(14.0)
        .strong()
        .color(Color32::WHITE);
    let btn = if let Some(tex) = icon {
        egui::Button::image_and_text(ImageSource::from((tex.id(), Vec2::splat(15.0))), text)
    } else {
        egui::Button::new(text)
    }
    .fill(SUCCESS_PRIMARY)
    .stroke(Stroke::NONE)
    .rounding(Rounding::same(CORNER_RADIUS))
    .min_size(Vec2::new(0.0, 36.0));

    ui.add_enabled(enabled, btn).clicked()
}

fn danger_button(ui: &mut egui::Ui, label: &str, icon: Option<&TextureHandle>) -> bool {
    let text = RichText::new(label)
        .size(14.5)
        .strong()
        .color(Color32::WHITE);
    let btn = if let Some(tex) = icon {
        egui::Button::image_and_text(ImageSource::from((tex.id(), Vec2::splat(16.0))), text)
    } else {
        egui::Button::new(text)
    }
    .fill(DANGER_PRIMARY)
    .stroke(Stroke::NONE)
    .rounding(Rounding::same(CORNER_RADIUS));

    ui.add_sized([ui.available_width(), 40.0], btn).clicked()
}

fn centered_studio_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let card_w = ui.available_width().min(580.0);
    let side_pad = ((ui.available_width() - card_w) * 0.5).max(0.0);
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(side_pad);
            ui.allocate_ui_with_layout(
                Vec2::new(card_w, ui.available_height()),
                Layout::top_down(Align::LEFT),
                |ui| {
                    card_frame()
                        .inner_margin(Margin::symmetric(24.0, 22.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            add_contents(ui);
                        });
                },
            );
        });
    });
}

impl eframe::App for HerolapseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_ui(ctx);
    }
}

fn draw_histogram(ui: &mut egui::Ui, hist: &Histogram, active_min: f64, active_max: f64) {
    let w = ui.available_width().max(60.0);
    let h = 44.0_f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, INPUT_BG);

    let max_count = hist.bins.iter().copied().max().unwrap_or(0);
    if max_count == 0 || hist.bins.is_empty() {
        return;
    }

    let n = hist.bins.len();
    let pad = 3.0_f32;
    let inner_w = (rect.width() - pad * 2.0).max(1.0);
    let inner_h = (rect.height() - pad * 2.0).max(1.0);
    let step = inner_w / n as f32;
    let bar_w = (step - 1.5).max(1.5);
    let span = (hist.max - hist.min).max(0.0);

    for (i, &count) in hist.bins.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let frac = count as f32 / max_count as f32;
        let bar_h = (frac * inner_h).max(2.0);
        let x0 = rect.min.x + pad + i as f32 * step;
        let y0 = rect.max.y - pad - bar_h;
        let bin_center = if span > f64::EPSILON {
            hist.min + ((i as f64 + 0.5) / n as f64) * span
        } else {
            hist.min
        };
        let in_range = bin_center >= active_min && bin_center <= active_max;
        let color = if in_range {
            ACCENT_PRIMARY
        } else {
            Color32::from_rgb(0x4B, 0x55, 0x63)
        };
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(bar_w, bar_h)),
            1.5,
            color,
        );
    }
}

fn compact_drawer_toggle_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&TextureHandle>,
    open: bool,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let fill = if open {
        ACCENT_SOFT
    } else if resp.hovered() {
        HOVER_BG
    } else {
        CARD_BG
    };
    let border = if open || resp.hovered() {
        ACCENT_PRIMARY
    } else {
        CARD_BORDER
    };
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::same(CORNER_RADIUS), fill);
    painter.rect_stroke(
        rect,
        Rounding::same(CORNER_RADIUS),
        Stroke::new(1.0_f32, border),
    );

    let mut x = rect.min.x + 12.0;
    if let Some(tex) = icon {
        let icon_rect =
            Rect::from_center_size(Pos2::new(x + 7.5, rect.center().y), Vec2::splat(15.0));
        painter.image(
            tex.id(),
            icon_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        x += 22.0;
    }

    painter.text(
        Pos2::new(x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        TEXT_PRIMARY,
    );

    // Draw crisp vector chevron on the right (no font glyph dependency)
    let cx = rect.max.x - 18.0;
    let cy = rect.center().y;
    let chevron_stroke = Stroke::new(1.8_f32, TEXT_PRIMARY);
    if open {
        painter.line_segment(
            [Pos2::new(cx - 4.5, cy + 2.0), Pos2::new(cx, cy - 2.5)],
            chevron_stroke,
        );
        painter.line_segment(
            [Pos2::new(cx, cy - 2.5), Pos2::new(cx + 4.5, cy + 2.0)],
            chevron_stroke,
        );
    } else {
        painter.line_segment(
            [Pos2::new(cx - 4.5, cy - 2.0), Pos2::new(cx, cy + 2.5)],
            chevron_stroke,
        );
        painter.line_segment(
            [Pos2::new(cx, cy + 2.5), Pos2::new(cx + 4.5, cy - 2.0)],
            chevron_stroke,
        );
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn filtered_selection_banner(ui: &mut egui::Ui, lang: Language, count: usize) -> bool {
    let mut cleared = false;
    Frame::none()
        .fill(ACCENT_SOFT)
        .stroke(Stroke::new(1.0_f32, ACCENT_PRIMARY))
        .rounding(Rounding::same(CORNER_RADIUS))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            let total_w = ui.available_width();
            ui.set_width(total_w);
            ui.horizontal(|ui| {
                let btn_reserve = 72.0_f32;
                let label_w = (total_w - btn_reserve - 8.0).max(80.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(label_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{} {}",
                                    t(lang, TextKey::UsingFilteredSelection),
                                    count
                                ))
                                .size(12.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                            )
                            .wrap(),
                        );
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button(t(lang, TextKey::ClearSelection)).clicked() {
                        cleared = true;
                    }
                });
            });
        });
    cleared
}
