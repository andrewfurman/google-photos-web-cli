//! Editing photo metadata: description (`AQNOFd`), location (`EtUHOe`), and dates (`dates.rs`).
//!
//! - `AQNOFd` sets or clears a photo's description/caption: `[null, description, dedup_key]`.
//! - `EtUHOe` sets location (`[[[null, dedup_key], …], [2, [lat_e7, lon_e7], [v1, v2], [null, null, scale], place_id]]`)
//!   or clears it (`[[[null, dedup_key], …], [1]]`).
//! Both request shapes follow xob0t/Google-Photos-Toolkit `setItemDescription` / `setItemGeoData` /
//! `deleteItemGeoData` (MIT). Everything here is pure and unit-tested; requests are sent by `client.rs`.
use crate::dates::{self, DatedItem};
use crate::protocol::field;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

/// Items per `EtUHOe` location write batch.
pub const LOCATION_WRITE_BATCH: usize = 50;

/// Items per `qbU1tc` rotate write batch.
pub const ROTATE_WRITE_BATCH: usize = 50;

/// Clockwise/counter-clockwise rotation enum for `qbU1tc` (`PhotosWebRotateItems`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// +90 degrees clockwise (rotate right).
    Cw90,
    /// 180 degrees.
    Deg180,
    /// -90 degrees / 270 degrees clockwise (rotate left).
    Ccw90,
}

impl Rotation {
    /// Parse a user-supplied rotation value (`90`, `180`, `270`, `-90`, `left`, `right`, `cw`, `ccw`).
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "90" | "+90" | "cw" | "90cw" | "right" => Ok(Self::Cw90),
            "180" | "+180" | "-180" => Ok(Self::Deg180),
            "270" | "+270" | "-90" | "ccw" | "90ccw" | "left" => Ok(Self::Ccw90),
            other => bail!(
                "Invalid --rotate value {other:?}. Use 90/right/cw, 180, or 270/-90/left/ccw"
            ),
        }
    }

    /// Wire enum value expected by Google Photos `PhotosWebRotateItems` (`qbU1tc`).
    pub fn wire_code(self) -> i32 {
        match self {
            Self::Cw90 => 2,
            Self::Deg180 => 3,
            Self::Ccw90 => 4,
        }
    }

    /// Human-readable label for CLI output and JSON reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cw90 => "90° CW",
            Self::Deg180 => "180°",
            Self::Ccw90 => "90° CCW",
        }
    }
}

/// `qbU1tc` (`PhotosWebRotateItems`) request payload to rotate one or more library items.
pub fn rotate_payload(dedup_keys: &[&str], rot: Rotation) -> Value {
    let items: Vec<Value> = dedup_keys
        .iter()
        .map(|k| json!([[null, k], [rot.wire_code()]]))
        .collect();
    json!([items, null])
}

/// Tolerance when confirming written coordinates from Google's 1e7-scaled reply (~1 meter).
const COORD_TOLERANCE: f64 = 1e-5;

/// Default visible viewport half-span in 1e7-scaled degrees (~0.001 deg ≈ 111 m).
const VIEWPORT_DELTA_E7: i64 = 10_000;

/// Current editable metadata for one library item from `fDcn4b`.
#[derive(Debug, Clone, PartialEq)]
pub struct MetadataItem {
    pub id: String,
    pub dedup_key: String,
    pub filename: Option<String>,
    pub taken_ms: Option<i64>,
    pub offset_ms: Option<i64>,
    pub description: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub location_labels: Vec<String>,
}

impl MetadataItem {
    pub fn as_dated(&self) -> Result<DatedItem> {
        let taken_ms = self
            .taken_ms
            .context("Google returned no capture date for this photo")?;
        Ok(DatedItem {
            id: self.id.clone(),
            dedup_key: self.dedup_key.clone(),
            filename: self.filename.clone(),
            taken_ms,
            offset_ms: self.offset_ms,
        })
    }

    pub fn taken_at(&self) -> Option<String> {
        self.as_dated().ok().map(|d| d.taken_at())
    }

    pub fn location_summary(&self) -> Option<LocationSummary> {
        if self.latitude.is_none() && self.longitude.is_none() && self.location_labels.is_empty() {
            return None;
        }
        Some(LocationSummary {
            latitude: self.latitude,
            longitude: self.longitude,
            labels: self.location_labels.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocationSummary {
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub labels: Vec<String>,
}

/// Target geographic coordinates (and optional Google Maps place ID) for `EtUHOe`.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoPoint {
    pub lat: f64,
    pub lon: f64,
    pub scale: i32,
    pub place_id: Option<String>,
}

impl GeoPoint {
    pub fn new(lat: f64, lon: f64, scale: i32, place_id: Option<String>) -> Result<Self> {
        if !lat.is_finite() || !(-90.0..=90.0).contains(&lat) {
            bail!("Invalid latitude {lat}: must be between -90 and 90");
        }
        if !lon.is_finite() || !(-180.0..=180.0).contains(&lon) {
            bail!("Invalid longitude {lon}: must be between -180 and 180");
        }
        if scale < 1 {
            bail!("Invalid --scale {scale}: must be at least 1");
        }
        let place_id = place_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(Self {
            lat,
            lon,
            scale,
            place_id,
        })
    }

    pub fn lat_e7(&self) -> i64 {
        (self.lat * 1e7).round() as i64
    }

    pub fn lon_e7(&self) -> i64 {
        (self.lon * 1e7).round() as i64
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocationEdit {
    Set(GeoPoint),
    Clear,
}

impl LocationEdit {
    pub fn matches(&self, item: &MetadataItem) -> bool {
        match self {
            LocationEdit::Set(geo) => match (item.latitude, item.longitude) {
                (Some(lat), Some(lon)) => {
                    (lat - geo.lat).abs() <= COORD_TOLERANCE
                        && (lon - geo.lon).abs() <= COORD_TOLERANCE
                }
                _ => false,
            },
            LocationEdit::Clear => {
                item.latitude.is_none()
                    && item.longitude.is_none()
                    && item.location_labels.is_empty()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DescriptionEdit {
    Set(String),
    Clear,
}

impl DescriptionEdit {
    pub fn target_text(&self) -> &str {
        match self {
            DescriptionEdit::Set(text) => text.as_str(),
            DescriptionEdit::Clear => "",
        }
    }

    pub fn matches(&self, item: &MetadataItem) -> bool {
        let current = item.description.as_deref().unwrap_or("");
        current == self.target_text()
    }
}

/// Parse editable metadata from an `fDcn4b` reply (`[record, …]`).
pub fn parse_metadata(ext: &Value, requested: &str) -> Result<MetadataItem> {
    let record = field(ext, 0);
    let dedup_key = field(record, 11)
        .as_str()
        .filter(|k| {
            !k.is_empty()
                && k.len() <= 256
                && k.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        })
        .context("Google returned no item key for this photo (not in your library?)")?;
    let description = field(record, 1)
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let filename = field(record, 2)
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let taken_ms = field(record, 3).as_i64();
    let offset_ms = field(record, 4).as_i64();

    let gps = field(field(record, 9), 0);
    let gps = if gps.is_array() {
        gps
    } else {
        field(field(record, 13), 0)
    };
    let latitude = field(gps, 0)
        .as_f64()
        .map(|n| n / 1e7)
        .filter(|n| (-90.0..=90.0).contains(n));
    let longitude = field(gps, 1)
        .as_f64()
        .map(|n| n / 1e7)
        .filter(|n| (-180.0..=180.0).contains(n));

    let mut location_labels = Vec::new();
    if let Some(groups) = field(field(record, 13), 2).as_array() {
        for group in groups {
            if let Some(names) = field(group, 1).as_array() {
                for label in names {
                    if let Some(name) = field(label, 0).as_str().filter(|s| !s.is_empty()) {
                        let name = name.to_owned();
                        if !location_labels.contains(&name) {
                            location_labels.push(name);
                        }
                    }
                }
            }
        }
    }

    Ok(MetadataItem {
        id: requested.to_owned(),
        dedup_key: dedup_key.to_owned(),
        filename,
        taken_ms,
        offset_ms,
        description,
        latitude,
        longitude,
        location_labels,
    })
}

/// `AQNOFd` request payload to set (or clear with `""`) a photo's description/caption.
pub fn description_payload(dedup_key: &str, description: &str) -> Value {
    json!([null, description, dedup_key])
}

/// Default syntactically valid Google Place ID used when `--place-id` is omitted.
/// `EtUHOe` rejects empty/null place IDs with RPC code 3, while still reverse-geocoding
/// the exact `[lat_e7, lon_e7]` coordinates we supply.
const DEFAULT_PLACE_ID: &str = "ChIJ0zQ6r2vZmoAReQ0e5e4e5e4";

/// `EtUHOe` request payload to set geographic coordinates (and optional place ID) on one or more items.
pub fn set_location_payload(dedup_keys: &[&str], geo: &GeoPoint) -> Value {
    let keys: Vec<Value> = dedup_keys.iter().map(|k| json!([null, k])).collect();
    let lat = geo.lat_e7();
    let lon = geo.lon_e7();
    let min_lat = (lat - VIEWPORT_DELTA_E7).max(-900_000_000);
    let max_lat = (lat + VIEWPORT_DELTA_E7).min(900_000_000);
    let min_lon = (lon - VIEWPORT_DELTA_E7).max(-1_800_000_000);
    let max_lon = (lon + VIEWPORT_DELTA_E7).min(1_800_000_000);
    let place = geo.place_id.as_deref().unwrap_or(DEFAULT_PLACE_ID);
    json!([
        keys,
        [
            2,
            [lat, lon],
            [[min_lat, min_lon], [max_lat, max_lon]],
            [null, null, geo.scale],
            place
        ]
    ])
}

/// `EtUHOe` request payload to remove location data from one or more items.
pub fn clear_location_payload(dedup_keys: &[&str]) -> Value {
    let keys: Vec<Value> = dedup_keys.iter().map(|k| json!([null, k])).collect();
    json!([keys, [1]])
}

/// Helper to plan date changes directly from `MetadataItem`s.
pub fn plan_dates(
    items: &[MetadataItem],
    how: &dates::Plan,
    zone: dates::Zone,
) -> Result<Vec<dates::Target>> {
    let dated: Vec<DatedItem> = items
        .iter()
        .map(MetadataItem::as_dated)
        .collect::<Result<_>>()?;
    dates::plan(&dated, how, zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ext(desc: Option<&str>, gps: Option<(i64, i64)>) -> Value {
        let mut rec = vec![Value::Null; 15];
        rec[0] = json!("AF1QipSyntheticPhoto");
        if let Some(d) = desc {
            rec[1] = json!(d);
        }
        rec[2] = json!("1893 - Austin Nevada.jpg");
        rec[3] = json!(-1893456000000_i64);
        rec[4] = json!(-28800000_i64);
        if let Some((lat, lon)) = gps {
            rec[9] = json!([[lat, lon]]);
        }
        rec[11] = json!("dedup_key_123");
        json!([rec])
    }

    #[test]
    fn parses_metadata_with_description_and_gps() {
        let ext = sample_ext(Some("Austin panorama"), Some((394930000, -1170695000)));
        let item = parse_metadata(&ext, "AF1QipSyntheticPhoto").unwrap();
        assert_eq!(item.dedup_key, "dedup_key_123");
        assert_eq!(item.description.as_deref(), Some("Austin panorama"));
        assert!((item.latitude.unwrap() - 39.493).abs() < 1e-6);
        assert!((item.longitude.unwrap() - (-117.0695)).abs() < 1e-6);
    }

    #[test]
    fn geo_point_validates_bounds_and_scales_e7() {
        assert!(GeoPoint::new(91.0, 0.0, 1, None).is_err());
        assert!(GeoPoint::new(0.0, -181.0, 1, None).is_err());
        assert!(GeoPoint::new(0.0, 0.0, 0, None).is_err());
        let g = GeoPoint::new(39.493, -117.0695, 1, Some("ChIJtest".into())).unwrap();
        assert_eq!(g.lat_e7(), 394_930_000);
        assert_eq!(g.lon_e7(), -1_170_695_000);
    }

    #[test]
    fn builds_aqnofd_and_etuhoe_payloads() {
        assert_eq!(
            description_payload("k1", "Hello"),
            json!([null, "Hello", "k1"])
        );
        let geo = GeoPoint::new(39.493, -117.0695, 1, None).unwrap();
        let set = set_location_payload(&["k1", "k2"], &geo);
        assert_eq!(set[0], json!([[null, "k1"], [null, "k2"]]));
        assert_eq!(set[1][0], json!(2));
        assert_eq!(set[1][1], json!([394_930_000, -1_170_695_000]));
        assert_eq!(set[1][3], json!([null, null, 1]));
        assert_eq!(set[1][4], json!(DEFAULT_PLACE_ID));
        assert_eq!(
            clear_location_payload(&["k1"]),
            json!([[[null, "k1"]], [1]])
        );
    }

    #[test]
    fn location_and_description_match_checks() {
        let ext = sample_ext(Some("Note"), Some((394930000, -1170695000)));
        let item = parse_metadata(&ext, "AF1QipSyntheticPhoto").unwrap();
        let geo = GeoPoint::new(39.493, -117.0695, 1, None).unwrap();
        assert!(LocationEdit::Set(geo).matches(&item));
        assert!(!LocationEdit::Clear.matches(&item));
        assert!(DescriptionEdit::Set("Note".into()).matches(&item));
        assert!(!DescriptionEdit::Clear.matches(&item));

        let empty = parse_metadata(&sample_ext(None, None), "AF1QipSyntheticPhoto").unwrap();
        assert!(LocationEdit::Clear.matches(&empty));
        assert!(DescriptionEdit::Clear.matches(&empty));
    }
}
