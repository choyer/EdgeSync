//! Extensible set of Lucide-style 24×24 SVG activity icons.
//!
//! Currently covers cycling subdisciplines plus mountain unicycling and
//! distance unicycling, structured by [`ActivityCategory`] so additional
//! sports (running, swimming, snow, etc.) can be added cleanly later.

/// Top-level sport category for grouping activity icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivityCategory {
    Cycling,
}

impl ActivityCategory {
    /// Every registered activity category in display order.
    pub const ALL: &'static [Self] = &[Self::Cycling];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cycling => "Cycling & Unicycling",
        }
    }
}

/// Supported activity discipline icons (24×24 stroke-only SVGs in `assets/icons/activities/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivityIcon {
    RoadCycling,
    GravelCycling,
    MountainBiking,
    Cyclocross,
    IndoorCycling,
    VirtualCycling,
    EBike,
    EMtb,
    Bmx,
    CommutingCycling,
    TrackCycling,
    MountainUnicycling,
    DistanceUnicycling,
}

impl ActivityIcon {
    /// Every registered activity icon in display order.
    pub const ALL: &'static [Self] = &[
        Self::RoadCycling,
        Self::GravelCycling,
        Self::MountainBiking,
        Self::Cyclocross,
        Self::IndoorCycling,
        Self::VirtualCycling,
        Self::EBike,
        Self::EMtb,
        Self::Bmx,
        Self::CommutingCycling,
        Self::TrackCycling,
        Self::MountainUnicycling,
        Self::DistanceUnicycling,
    ];

    /// Top-level sport category.
    #[must_use]
    pub const fn category(self) -> ActivityCategory {
        match self {
            Self::RoadCycling
            | Self::GravelCycling
            | Self::MountainBiking
            | Self::Cyclocross
            | Self::IndoorCycling
            | Self::VirtualCycling
            | Self::EBike
            | Self::EMtb
            | Self::Bmx
            | Self::CommutingCycling
            | Self::TrackCycling
            | Self::MountainUnicycling
            | Self::DistanceUnicycling => ActivityCategory::Cycling,
        }
    }

    /// Kebab-case asset slug matching `assets/icons/activities/<slug>.svg`.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::RoadCycling => "road-cycling",
            Self::GravelCycling => "gravel-cycling",
            Self::MountainBiking => "mountain-biking",
            Self::Cyclocross => "cyclocross",
            Self::IndoorCycling => "indoor-cycling",
            Self::VirtualCycling => "virtual-cycling",
            Self::EBike => "ebike-cycling",
            Self::EMtb => "emtb-cycling",
            Self::Bmx => "bmx",
            Self::CommutingCycling => "commuting-cycling",
            Self::TrackCycling => "track-cycling",
            Self::MountainUnicycling => "mountain-unicycling",
            Self::DistanceUnicycling => "distance-unicycling",
        }
    }

    /// Stable code persisted in `RideMetadata.sport_type`.
    ///
    /// Preserves compatibility with existing Strava codes (`Ride`, `GravelRide`,
    /// `MountainBikeRide`, `VirtualRide`, `EBikeRide`, `EMountainBikeRide`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::RoadCycling => "Ride",
            Self::GravelCycling => "GravelRide",
            Self::MountainBiking => "MountainBikeRide",
            Self::Cyclocross => "Cyclocross",
            Self::IndoorCycling => "IndoorCycling",
            Self::VirtualCycling => "VirtualRide",
            Self::EBike => "EBikeRide",
            Self::EMtb => "EMountainBikeRide",
            Self::Bmx => "Bmx",
            Self::CommutingCycling => "CommuteCycling",
            Self::TrackCycling => "TrackCycling",
            Self::MountainUnicycling => "MountainUnicycling",
            Self::DistanceUnicycling => "DistanceUnicycling",
        }
    }

    /// Compact label for segmented buttons and badges.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::RoadCycling => "Road",
            Self::GravelCycling => "Gravel",
            Self::MountainBiking => "MTB",
            Self::Cyclocross => "Cyclocross",
            Self::IndoorCycling => "Indoor",
            Self::VirtualCycling => "Virtual",
            Self::EBike => "E-Bike",
            Self::EMtb => "E-MTB",
            Self::Bmx => "BMX",
            Self::CommutingCycling => "Commute",
            Self::TrackCycling => "Track / TT",
            Self::MountainUnicycling => "MUni",
            Self::DistanceUnicycling => "Distance Uni",
        }
    }

    /// Full human-readable activity discipline name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::RoadCycling => "Road Cycling",
            Self::GravelCycling => "Gravel Cycling",
            Self::MountainBiking => "Mountain Biking",
            Self::Cyclocross => "Cyclocross",
            Self::IndoorCycling => "Indoor Cycling",
            Self::VirtualCycling => "Virtual Cycling",
            Self::EBike => "E-Bike",
            Self::EMtb => "E-MTB",
            Self::Bmx => "BMX",
            Self::CommutingCycling => "Commuting",
            Self::TrackCycling => "Track / Time Trial",
            Self::MountainUnicycling => "Mountain Unicycling",
            Self::DistanceUnicycling => "Distance Unicycling",
        }
    }

    /// Nearest valid Strava API v3 `sport_type` value for uploads.
    #[must_use]
    pub const fn strava_sport_type(self) -> &'static str {
        match self {
            Self::RoadCycling
            | Self::IndoorCycling
            | Self::Bmx
            | Self::CommutingCycling
            | Self::TrackCycling
            | Self::DistanceUnicycling => "Ride",
            Self::GravelCycling | Self::Cyclocross => "GravelRide",
            Self::MountainBiking | Self::MountainUnicycling => "MountainBikeRide",
            Self::VirtualCycling => "VirtualRide",
            Self::EBike => "EBikeRide",
            Self::EMtb => "EMountainBikeRide",
        }
    }

    /// Embedded Lucide-style 24×24 SVG source (`stroke="currentColor"`).
    #[must_use]
    pub const fn svg(self) -> &'static str {
        match self {
            Self::RoadCycling => include_str!("../assets/icons/activities/road-cycling.svg"),
            Self::GravelCycling => include_str!("../assets/icons/activities/gravel-cycling.svg"),
            Self::MountainBiking => include_str!("../assets/icons/activities/mountain-biking.svg"),
            Self::Cyclocross => include_str!("../assets/icons/activities/cyclocross.svg"),
            Self::IndoorCycling => include_str!("../assets/icons/activities/indoor-cycling.svg"),
            Self::VirtualCycling => include_str!("../assets/icons/activities/virtual-cycling.svg"),
            Self::EBike => include_str!("../assets/icons/activities/ebike-cycling.svg"),
            Self::EMtb => include_str!("../assets/icons/activities/emtb-cycling.svg"),
            Self::Bmx => include_str!("../assets/icons/activities/bmx.svg"),
            Self::CommutingCycling => {
                include_str!("../assets/icons/activities/commuting-cycling.svg")
            }
            Self::TrackCycling => include_str!("../assets/icons/activities/track-cycling.svg"),
            Self::MountainUnicycling => {
                include_str!("../assets/icons/activities/mountain-unicycling.svg")
            }
            Self::DistanceUnicycling => {
                include_str!("../assets/icons/activities/distance-unicycling.svg")
            }
        }
    }

    /// Looks up an icon by its asset slug (e.g. `"mountain-unicycling"`).
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|icon| icon.slug() == slug)
    }

    /// Looks up an icon by persisted `RideMetadata.sport_type` code or slug.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        let trimmed = code.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|icon| icon.code().eq_ignore_ascii_case(trimmed) || icon.slug() == trimmed)
    }

    /// Resolves a persisted `sport_type` string to a valid Strava API v3 `sport_type`.
    #[must_use]
    pub fn strava_sport_type_for_code(code: &str) -> &str {
        if let Some(icon) = Self::from_code(code) {
            icon.strava_sport_type()
        } else {
            code.trim()
        }
    }

    /// Picks the best activity icon from optional draft metadata and `.fit` sport string.
    #[must_use]
    pub fn for_activity(
        metadata_sport_type: Option<&str>,
        fit_sport: &str,
        trainer: bool,
        commute: bool,
    ) -> Self {
        if let Some(code) = metadata_sport_type
            && let Some(icon) = Self::from_code(code)
            && icon != Self::RoadCycling
        {
            return icon;
        }
        if trainer {
            return Self::IndoorCycling;
        }
        if commute {
            return Self::CommutingCycling;
        }
        let lower = fit_sport.to_ascii_lowercase();
        if lower.contains("mountain") && lower.contains("unicycl") {
            Self::MountainUnicycling
        } else if lower.contains("unicycl") {
            Self::DistanceUnicycling
        } else if lower.contains("e_bike") || lower.contains("ebike") {
            if lower.contains("mountain") || lower.contains("mtb") {
                Self::EMtb
            } else {
                Self::EBike
            }
        } else if lower.contains("gravel") {
            Self::GravelCycling
        } else if lower.contains("mountain") || lower.contains("mtb") {
            Self::MountainBiking
        } else if lower.contains("cyclocross") {
            Self::Cyclocross
        } else if lower.contains("virtual") {
            Self::VirtualCycling
        } else if lower.contains("indoor") || lower.contains("trainer") {
            Self::IndoorCycling
        } else if lower.contains("bmx") {
            Self::Bmx
        } else if lower.contains("commut") {
            Self::CommutingCycling
        } else if lower.contains("track") || lower.contains("time trial") {
            Self::TrackCycling
        } else {
            Self::RoadCycling
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_activity_icons_have_valid_svgs_and_roundtrip_codes() {
        assert_eq!(ActivityIcon::ALL.len(), 13);
        for &cat in ActivityCategory::ALL {
            assert!(!cat.label().is_empty());
        }
        for &icon in ActivityIcon::ALL {
            assert_eq!(icon.category(), ActivityCategory::Cycling);
            assert_eq!(ActivityIcon::from_slug(icon.slug()), Some(icon));
            assert_eq!(ActivityIcon::from_code(icon.code()), Some(icon));
            assert!(icon.svg().contains("<svg "));
            assert!(icon.svg().contains("viewBox=\"0 0 24 24\""));
            assert!(icon.svg().contains("stroke=\"currentColor\""));
            assert!(!icon.label().is_empty());
            assert!(!icon.short_label().is_empty());
        }
    }

    #[test]
    fn maps_unicycling_and_subdisciplines_to_valid_strava_sport_types() {
        let valid_strava = [
            "Ride",
            "GravelRide",
            "MountainBikeRide",
            "VirtualRide",
            "EBikeRide",
            "EMountainBikeRide",
        ];
        for &icon in ActivityIcon::ALL {
            assert!(
                valid_strava.contains(&icon.strava_sport_type()),
                "{icon:?} mapped to unexpected Strava sport_type {}",
                icon.strava_sport_type()
            );
        }
        assert_eq!(
            ActivityIcon::strava_sport_type_for_code("MountainUnicycling"),
            "MountainBikeRide"
        );
        assert_eq!(
            ActivityIcon::strava_sport_type_for_code("DistanceUnicycling"),
            "Ride"
        );
        assert_eq!(
            ActivityIcon::strava_sport_type_for_code("Cyclocross"),
            "GravelRide"
        );
    }

    #[test]
    fn resolves_activity_icon_from_metadata_flags_and_fit_sport() {
        assert_eq!(
            ActivityIcon::for_activity(Some("MountainUnicycling"), "Cycling", false, false),
            ActivityIcon::MountainUnicycling
        );
        assert_eq!(
            ActivityIcon::for_activity(Some("DistanceUnicycling"), "Cycling", false, false),
            ActivityIcon::DistanceUnicycling
        );
        assert_eq!(
            ActivityIcon::for_activity(Some("Ride"), "Cycling", true, false),
            ActivityIcon::IndoorCycling
        );
        assert_eq!(
            ActivityIcon::for_activity(Some("Ride"), "Cycling", false, true),
            ActivityIcon::CommutingCycling
        );
        assert_eq!(
            ActivityIcon::for_activity(None, "Gravel cycling", false, false),
            ActivityIcon::GravelCycling
        );
    }
}
