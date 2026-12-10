use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SimilarityKind {
    Exact,
    Similar,
    /// Same capture date+time but different content (e.g. burst, edited copy)
    SameDate,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEntry {
    pub path: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// ISO-8601 string so Vue can parse it easily
    pub modified: String,
    pub is_original: bool,
    // Populated only by scan_for_metadata (used for sorting in metadata mode)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_taken: Option<String>,    // EXIF DateTimeOriginal, ISO-8601
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gps_latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gps_longitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,        // "Make Model"
    /// Laplacian variance of the image (higher = sharper). None for HEIC or on decode failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_score: Option<f64>,
}

/// Which criterion to use when selecting the "original" within a duplicate group.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RetentionRule {
    /// Keep the copy with the highest pixel count (width × height). Default.
    HighestResolution,
    /// Keep the copy with the earliest capture/modified date.
    OldestDate,
    /// Keep the copy with the most recent capture/modified date.
    NewestDate,
    /// Keep the copy whose filename matches a simple glob pattern (e.g. `IMG_*`).
    /// Falls back to `HighestResolution` if no file matches.
    FilenamePattern { pattern: String },
    /// Keep the sharpest copy (highest Laplacian variance).
    /// Falls back to `HighestResolution` for files without a blur score.
    HighestSharpness,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub kind: SimilarityKind,
    pub entries: Vec<ImageEntry>,
    /// Exact content matches score 100. Visual scores are capped at 99.
    /// A timestamp group can have no visual score.
    pub similarity: Option<u8>,
}

/// Full EXIF + file metadata for the metadata panel
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageMetadata {
    // File info
    pub file_size: u64,
    pub width: u32,
    pub height: u32,
    pub format: String,
    // Camera
    pub make: Option<String>,
    pub model: Option<String>,
    pub software: Option<String>,
    // Dates
    pub date_time_original: Option<String>,
    pub date_time: Option<String>,
    // Exposure
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso_speed: Option<u32>,
    pub focal_length: Option<String>,
    pub flash: Option<String>,
    pub white_balance: Option<String>,
    pub exposure_mode: Option<String>,
    pub exposure_program: Option<String>,
    pub metering_mode: Option<String>,
    // Lens
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    // GPS
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    pub gps_altitude: Option<f64>,
    // Editable fields
    pub image_description: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub orientation: Option<u16>,
}

/// Fields the user can modify in the metadata panel
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataUpdate {
    pub date_time_original: Option<String>,
    pub image_description: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub gps_latitude: Option<f64>,
    pub gps_longitude: Option<f64>,
    /// None = don't touch, Some("v") = set to v.
    pub make: Option<String>,
    /// None = don't touch, Some("v") = set to v.
    pub model: Option<String>,
    /// true = delete both Make and Model tags from the file.
    #[serde(default)]
    pub delete_device: bool,
    /// true = delete all GPS location tags from the file.
    #[serde(default)]
    pub delete_gps: bool,
}

/// Reason a file was skipped during a scan.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FailedFileKind {
    PermissionDenied,
    NotFound,
    UnsupportedFormat,
    CorruptedFile,
    IoError,
    ConversionFailed,
}

impl FailedFileKind {
    pub fn from_io(e: &std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::IoError,
        }
    }
}

/// A file that could not be read or decoded during a scan.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedFile {
    pub path: String,
    pub kind: FailedFileKind,
}

/// Emitted during phase 1 (file hashing)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub scanned: usize,
    pub total: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub groups: Vec<DuplicateGroup>,
    pub failed_files: Vec<FailedFile>,
    pub partial_progress: Option<ScanProgress>,
}

impl ScanResult {
    pub fn interrupted(scanned: usize, total: usize) -> Self {
        Self { groups: vec![], failed_files: vec![], partial_progress: Some(ScanProgress { scanned, total }) }
    }
}

/// Emitted during phase 4 (perceptual analysis)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyzeProgress {
    pub analyzed: usize,
    pub total: usize,
    /// Human-readable label for the current phase
    pub phase: String,
}

/// Emitted during metadata scan (scan_for_metadata command)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaScanProgress {
    pub total: usize,
    pub processed: usize,
}

