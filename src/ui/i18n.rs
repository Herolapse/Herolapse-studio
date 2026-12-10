#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    En,
    It,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKey {
    AppTitle,
    LanguageLabel,
    TabHeroSelect,
    TabTimeStamper,
    TabSequenceBuilder,
    TabQuickTimelapse,
    FilterConfigTitle,
    SelectSource,
    SelectDestination,
    FastNasMode,
    NoFolderSelected,
    NoFileSelected,
    DateRangeLabel,
    TimeRangeLabel,
    WeekdaysLabel,
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
    EvFilterTitle,
    DetectedRange,
    To,
    QualityControlTitle,
    ExcludeBlurCheckbox,
    SharpnessThreshold,
    DatasetSharpnessInfo,
    ApplyFilters,
    CopyFilteredPhotos,
    Cancel,
    Cancelling,
    Ready,
    Completed,
    Cancelled,
    Scanning,
    Copying,
    PrevPage,
    NextPage,
    PageLabel,
    ShowingCount,
    ExcludeFrame,
    RestoreFrame,
    ResetExclusions,
    ExcludedLabel,
    Close,
    FilterPresets,
    PresetNamePlaceholder,
    SavePreset,
    DeletePreset,
    SendTo,
    UsingFilteredSelection,
    ClearSelection,
    ToggleFilters,
    TimeStamperTitle,
    SelectInputFolder,
    SelectOutputFolder,
    StartWatermark,
    DragHint,
    PositionLabel,
    PreviewUnavailable,
    SequenceBuilderTitle,
    InPlaceCheckbox,
    FilePrefixLabel,
    StartSequenceExport,
    QuickTimelapseTitle,
    ChooseVideoOutput,
    DurationSecsLabel,
    FpsLabel,
    AntiFlickerFadeCheckbox,
    GenerateTimelapse,
    FfmpegMissingTitle,
    FfmpegMissingPrompt,
    DownloadFfmpeg,
    DownloadingFfmpeg,
    FfmpegDownloadComplete,
    ErrMissingFolders,
    ErrMissingPrefix,
    ErrInvalidNumber,
    ErrNoSourceDir,
}

pub const ALL_TEXT_KEYS: &[TextKey] = &[
    TextKey::AppTitle,
    TextKey::LanguageLabel,
    TextKey::TabHeroSelect,
    TextKey::TabTimeStamper,
    TextKey::TabSequenceBuilder,
    TextKey::TabQuickTimelapse,
    TextKey::FilterConfigTitle,
    TextKey::SelectSource,
    TextKey::SelectDestination,
    TextKey::FastNasMode,
    TextKey::NoFolderSelected,
    TextKey::NoFileSelected,
    TextKey::DateRangeLabel,
    TextKey::TimeRangeLabel,
    TextKey::WeekdaysLabel,
    TextKey::Mon,
    TextKey::Tue,
    TextKey::Wed,
    TextKey::Thu,
    TextKey::Fri,
    TextKey::Sat,
    TextKey::Sun,
    TextKey::EvFilterTitle,
    TextKey::DetectedRange,
    TextKey::To,
    TextKey::QualityControlTitle,
    TextKey::ExcludeBlurCheckbox,
    TextKey::SharpnessThreshold,
    TextKey::DatasetSharpnessInfo,
    TextKey::ApplyFilters,
    TextKey::CopyFilteredPhotos,
    TextKey::Cancel,
    TextKey::Cancelling,
    TextKey::Ready,
    TextKey::Completed,
    TextKey::Cancelled,
    TextKey::Scanning,
    TextKey::Copying,
    TextKey::PrevPage,
    TextKey::NextPage,
    TextKey::PageLabel,
    TextKey::ShowingCount,
    TextKey::ExcludeFrame,
    TextKey::RestoreFrame,
    TextKey::ResetExclusions,
    TextKey::ExcludedLabel,
    TextKey::Close,
    TextKey::FilterPresets,
    TextKey::PresetNamePlaceholder,
    TextKey::SavePreset,
    TextKey::DeletePreset,
    TextKey::SendTo,
    TextKey::UsingFilteredSelection,
    TextKey::ClearSelection,
    TextKey::ToggleFilters,
    TextKey::TimeStamperTitle,
    TextKey::SelectInputFolder,
    TextKey::SelectOutputFolder,
    TextKey::StartWatermark,
    TextKey::DragHint,
    TextKey::PositionLabel,
    TextKey::PreviewUnavailable,
    TextKey::SequenceBuilderTitle,
    TextKey::InPlaceCheckbox,
    TextKey::FilePrefixLabel,
    TextKey::StartSequenceExport,
    TextKey::QuickTimelapseTitle,
    TextKey::ChooseVideoOutput,
    TextKey::DurationSecsLabel,
    TextKey::FpsLabel,
    TextKey::AntiFlickerFadeCheckbox,
    TextKey::GenerateTimelapse,
    TextKey::FfmpegMissingTitle,
    TextKey::FfmpegMissingPrompt,
    TextKey::DownloadFfmpeg,
    TextKey::DownloadingFfmpeg,
    TextKey::FfmpegDownloadComplete,
    TextKey::ErrMissingFolders,
    TextKey::ErrMissingPrefix,
    TextKey::ErrInvalidNumber,
    TextKey::ErrNoSourceDir,
];

pub fn t(lang: Language, key: TextKey) -> &'static str {
    match (lang, key) {
        (Language::En, TextKey::AppTitle) => "Herolapse Studio",
        (Language::It, TextKey::AppTitle) => "Herolapse Studio",

        (Language::En, TextKey::LanguageLabel) => "Language:",
        (Language::It, TextKey::LanguageLabel) => "Lingua:",

        (Language::En, TextKey::TabHeroSelect) => "Hero Select",
        (Language::It, TextKey::TabHeroSelect) => "Hero Select",

        (Language::En, TextKey::TabTimeStamper) => "TimeStamper",
        (Language::It, TextKey::TabTimeStamper) => "TimeStamper",

        (Language::En, TextKey::TabSequenceBuilder) => "Sequence Builder",
        (Language::It, TextKey::TabSequenceBuilder) => "Sequence Builder",

        (Language::En, TextKey::TabQuickTimelapse) => "Quick Timelapse",
        (Language::It, TextKey::TabQuickTimelapse) => "Quick Timelapse",

        (Language::En, TextKey::FilterConfigTitle) => "Filter Configuration",
        (Language::It, TextKey::FilterConfigTitle) => "Configurazione Filtri",

        (Language::En, TextKey::SelectSource) => "Source Folder",
        (Language::It, TextKey::SelectSource) => "Cartella Sorgente",

        (Language::En, TextKey::SelectDestination) => "Destination Folder",
        (Language::It, TextKey::SelectDestination) => "Cartella Destinazione",

        (Language::En, TextKey::FastNasMode) => "Fast NAS Mode (64 KB header)",
        (Language::It, TextKey::FastNasMode) => "Modalita NAS Veloce (header 64 KB)",

        (Language::En, TextKey::NoFolderSelected) => "No folder selected",
        (Language::It, TextKey::NoFolderSelected) => "Nessuna cartella",

        (Language::En, TextKey::NoFileSelected) => "No file selected",
        (Language::It, TextKey::NoFileSelected) => "Nessun file selezionato",

        (Language::En, TextKey::DateRangeLabel) => "Dates (YYYY-MM-DD)",
        (Language::It, TextKey::DateRangeLabel) => "Date (YYYY-MM-DD)",

        (Language::En, TextKey::TimeRangeLabel) => "Hours (HH:MM)",
        (Language::It, TextKey::TimeRangeLabel) => "Orari (HH:MM)",

        (Language::En, TextKey::WeekdaysLabel) => "Days of Week",
        (Language::It, TextKey::WeekdaysLabel) => "Giorni della Settimana",

        (Language::En, TextKey::Mon) => "Mon",
        (Language::It, TextKey::Mon) => "Lun",
        (Language::En, TextKey::Tue) => "Tue",
        (Language::It, TextKey::Tue) => "Mar",
        (Language::En, TextKey::Wed) => "Wed",
        (Language::It, TextKey::Wed) => "Mer",
        (Language::En, TextKey::Thu) => "Thu",
        (Language::It, TextKey::Thu) => "Gio",
        (Language::En, TextKey::Fri) => "Fri",
        (Language::It, TextKey::Fri) => "Ven",
        (Language::En, TextKey::Sat) => "Sat",
        (Language::It, TextKey::Sat) => "Sab",
        (Language::En, TextKey::Sun) => "Sun",
        (Language::It, TextKey::Sun) => "Dom",

        (Language::En, TextKey::EvFilterTitle) => "Exposure Filter (EV100)",
        (Language::It, TextKey::EvFilterTitle) => "Filtro Esposizione (EV100)",

        (Language::En, TextKey::DetectedRange) => "Detected range:",
        (Language::It, TextKey::DetectedRange) => "Range rilevato:",

        (Language::En, TextKey::To) => "to",
        (Language::It, TextKey::To) => "a",

        (Language::En, TextKey::QualityControlTitle) => "Quality Control",
        (Language::It, TextKey::QualityControlTitle) => "Controllo Qualita",

        (Language::En, TextKey::ExcludeBlurCheckbox) => "Exclude blurry / foggy photos",
        (Language::It, TextKey::ExcludeBlurCheckbox) => "Escludi foto sfocate/nebbia",

        (Language::En, TextKey::SharpnessThreshold) => "Sharpness threshold:",
        (Language::It, TextKey::SharpnessThreshold) => "Soglia nitidezza:",

        (Language::En, TextKey::DatasetSharpnessInfo) => "Dataset avg / recommended:",
        (Language::It, TextKey::DatasetSharpnessInfo) => "Media dataset / consigliata:",

        (Language::En, TextKey::ApplyFilters) => "Apply Filters",
        (Language::It, TextKey::ApplyFilters) => "Applica Filtri",

        (Language::En, TextKey::CopyFilteredPhotos) => "Copy Filtered Photos",
        (Language::It, TextKey::CopyFilteredPhotos) => "Copia Foto Filtrate",

        (Language::En, TextKey::Cancel) => "Cancel",
        (Language::It, TextKey::Cancel) => "Annulla",

        (Language::En, TextKey::Cancelling) => "Cancelling...",
        (Language::It, TextKey::Cancelling) => "Annullamento in corso...",

        (Language::En, TextKey::Ready) => "Ready",
        (Language::It, TextKey::Ready) => "Pronto",

        (Language::En, TextKey::Completed) => "Completed",
        (Language::It, TextKey::Completed) => "Completato",

        (Language::En, TextKey::Cancelled) => "Cancelled",
        (Language::It, TextKey::Cancelled) => "Annullato",

        (Language::En, TextKey::Scanning) => "Scanning",
        (Language::It, TextKey::Scanning) => "Scansione",

        (Language::En, TextKey::Copying) => "Copying",
        (Language::It, TextKey::Copying) => "Copia",

        (Language::En, TextKey::PrevPage) => "< Previous",
        (Language::It, TextKey::PrevPage) => "< Indietro",

        (Language::En, TextKey::NextPage) => "Next >",
        (Language::It, TextKey::NextPage) => "Avanti >",

        (Language::En, TextKey::PageLabel) => "Page",
        (Language::It, TextKey::PageLabel) => "Pagina",

        (Language::En, TextKey::ShowingCount) => "Filtered photos:",
        (Language::It, TextKey::ShowingCount) => "Foto filtrate:",

        (Language::En, TextKey::ExcludeFrame) => "Exclude Frame",
        (Language::It, TextKey::ExcludeFrame) => "Escludi Foto",

        (Language::En, TextKey::RestoreFrame) => "Restore Frame",
        (Language::It, TextKey::RestoreFrame) => "Ripristina Foto",

        (Language::En, TextKey::ResetExclusions) => "Reset Exclusions",
        (Language::It, TextKey::ResetExclusions) => "Ripristina Escluse",

        (Language::En, TextKey::ExcludedLabel) => "excluded",
        (Language::It, TextKey::ExcludedLabel) => "escluse",

        (Language::En, TextKey::Close) => "Close",
        (Language::It, TextKey::Close) => "Chiudi",

        (Language::En, TextKey::FilterPresets) => "Filter Presets",
        (Language::It, TextKey::FilterPresets) => "Preset Filtri",

        (Language::En, TextKey::PresetNamePlaceholder) => "Preset name...",
        (Language::It, TextKey::PresetNamePlaceholder) => "Nome preset...",

        (Language::En, TextKey::SavePreset) => "Save",
        (Language::It, TextKey::SavePreset) => "Salva",

        (Language::En, TextKey::DeletePreset) => "Delete",
        (Language::It, TextKey::DeletePreset) => "Elimina",

        (Language::En, TextKey::SendTo) => "Send to...",
        (Language::It, TextKey::SendTo) => "Invia a...",

        (Language::En, TextKey::UsingFilteredSelection) => "Using filtered photos from Hero Select:",
        (Language::It, TextKey::UsingFilteredSelection) => "Usando foto filtrate da Hero Select:",

        (Language::En, TextKey::ClearSelection) => "Clear",
        (Language::It, TextKey::ClearSelection) => "Rimuovi",

        (Language::En, TextKey::ToggleFilters) => "Show / Hide Filters",
        (Language::It, TextKey::ToggleFilters) => "Mostra / Nascondi Filtri",

        (Language::En, TextKey::TimeStamperTitle) => "Burn EXIF timestamps onto photos",
        (Language::It, TextKey::TimeStamperTitle) => "Aggiungi timestamp EXIF sulle foto",

        (Language::En, TextKey::SelectInputFolder) => "Select Input Folder",
        (Language::It, TextKey::SelectInputFolder) => "Seleziona Cartella Input",

        (Language::En, TextKey::SelectOutputFolder) => "Select Output Folder",
        (Language::It, TextKey::SelectOutputFolder) => "Seleziona Cartella Output",

        (Language::En, TextKey::StartWatermark) => "Start Watermark",
        (Language::It, TextKey::StartWatermark) => "Avvia Watermark",

        (Language::En, TextKey::DragHint) => "Drag the red timestamp box to place it",
        (Language::It, TextKey::DragHint) => "Trascina il riquadro rosso per posizionarlo",

        (Language::En, TextKey::PositionLabel) => "Position:",
        (Language::It, TextKey::PositionLabel) => "Posizione:",

        (Language::En, TextKey::PreviewUnavailable) => {
            "Select an input folder with JPEGs to preview"
        }
        (Language::It, TextKey::PreviewUnavailable) => {
            "Seleziona una cartella con JPEG per l'anteprima"
        }

        (Language::En, TextKey::SequenceBuilderTitle) => "Rename sequences for Adobe Premiere",
        (Language::It, TextKey::SequenceBuilderTitle) => "Rinomina sequenze per Adobe Premiere",

        (Language::En, TextKey::InPlaceCheckbox) => "In-place mode (rename original files)",
        (Language::It, TextKey::InPlaceCheckbox) => "Operazione in loco (rinomina file originali)",

        (Language::En, TextKey::FilePrefixLabel) => "File Prefix:",
        (Language::It, TextKey::FilePrefixLabel) => "Prefisso File:",

        (Language::En, TextKey::StartSequenceExport) => "Start Sequence Export",
        (Language::It, TextKey::StartSequenceExport) => "Avvia Esportazione Premiere",

        (Language::En, TextKey::QuickTimelapseTitle) => "Video Configuration",
        (Language::It, TextKey::QuickTimelapseTitle) => "Configurazione Video",

        (Language::En, TextKey::ChooseVideoOutput) => "Choose Video Destination",
        (Language::It, TextKey::ChooseVideoOutput) => "Scegli Destinazione Video",

        (Language::En, TextKey::DurationSecsLabel) => "Duration (s):",
        (Language::It, TextKey::DurationSecsLabel) => "Durata (s):",

        (Language::En, TextKey::FpsLabel) => "FPS:",
        (Language::It, TextKey::FpsLabel) => "FPS:",

        (Language::En, TextKey::AntiFlickerFadeCheckbox) => "Cross-fade (Anti-Flicker)",
        (Language::It, TextKey::AntiFlickerFadeCheckbox) => "Dissolvenza (Anti-Flicker)",

        (Language::En, TextKey::GenerateTimelapse) => "Generate Timelapse Video",
        (Language::It, TextKey::GenerateTimelapse) => "Genera Timelapse Video",

        (Language::En, TextKey::FfmpegMissingTitle) => "FFmpeg Not Found",
        (Language::It, TextKey::FfmpegMissingTitle) => "FFmpeg non trovato",

        (Language::En, TextKey::FfmpegMissingPrompt) => {
            "FFmpeg is required to render timelapse videos. Download it automatically from the matching Herolapse Studio release?"
        }
        (Language::It, TextKey::FfmpegMissingPrompt) => {
            "FFmpeg e necessario per creare i video timelapse. Scaricarlo automaticamente dalla release corrispondente di Herolapse Studio?"
        }

        (Language::En, TextKey::DownloadFfmpeg) => "Download FFmpeg",
        (Language::It, TextKey::DownloadFfmpeg) => "Scarica FFmpeg",

        (Language::En, TextKey::DownloadingFfmpeg) => "Downloading FFmpeg...",
        (Language::It, TextKey::DownloadingFfmpeg) => "Download di FFmpeg in corso...",

        (Language::En, TextKey::FfmpegDownloadComplete) => "FFmpeg downloaded successfully",
        (Language::It, TextKey::FfmpegDownloadComplete) => "FFmpeg scaricato con successo",

        (Language::En, TextKey::ErrMissingFolders) => {
            "Please select both input and output folders."
        }
        (Language::It, TextKey::ErrMissingFolders) => "Seleziona entrambe le cartelle.",

        (Language::En, TextKey::ErrMissingPrefix) => "Please enter a valid file prefix.",
        (Language::It, TextKey::ErrMissingPrefix) => "Inserisci un prefisso valido per i file.",

        (Language::En, TextKey::ErrInvalidNumber) => {
            "Invalid numeric input (Duration and FPS must be positive numbers)."
        }
        (Language::It, TextKey::ErrInvalidNumber) => {
            "Dati non validi (Durata e FPS devono essere numeri positivi)."
        }

        (Language::En, TextKey::ErrNoSourceDir) => "Please select a source folder first.",
        (Language::It, TextKey::ErrNoSourceDir) => "Seleziona prima una cartella sorgente.",
    }
}
