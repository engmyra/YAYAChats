//! Prayer times from the sun's position: latitude, longitude,
//! date and the chosen calculation method. No API, no internet.
//! A mosque may differ by a minute or two (it often adds a
//! precaution); the method and Asr madhab are selectable.

use chrono::{Datelike, NaiveDate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Mwl,
    Egypt,
    Makkah,
    Isna,
}

impl Method {
    pub(crate) const ALL: [Method; 4] = [Method::Mwl, Method::Egypt, Method::Makkah, Method::Isna];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Method::Mwl => "Muslim World League",
            Method::Egypt => "Egypt",
            Method::Makkah => "Makkah",
            Method::Isna => "ISNA",
        }
    }
    fn angles(self) -> (f64, Option<f64>) {
        match self {
            Method::Mwl => (18.0, Some(17.0)),
            Method::Egypt => (19.5, Some(17.5)),
            Method::Makkah => (18.5, None), // Isha = Maghrib + 90 min
            Method::Isna => (15.0, Some(15.0)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct City {
    pub(crate) name: &'static str,
    pub(crate) lat: f64,
    pub(crate) lon: f64,
    pub(crate) utc_offset: f64,
}

pub(crate) const CITIES: [City; 6] = [
    City {
        name: "Lusaka",
        lat: -15.3875,
        lon: 28.3228,
        utc_offset: 2.0,
    },
    City {
        name: "Cairo",
        lat: 30.0444,
        lon: 31.2357,
        utc_offset: 2.0,
    },
    City {
        name: "Makkah",
        lat: 21.4225,
        lon: 39.8262,
        utc_offset: 3.0,
    },
    City {
        name: "Dubai",
        lat: 25.2048,
        lon: 55.2708,
        utc_offset: 4.0,
    },
    City {
        name: "London",
        lat: 51.5074,
        lon: -0.1278,
        utc_offset: 0.0,
    },
    City {
        name: "Karachi",
        lat: 24.8608,
        lon: 67.0011,
        utc_offset: 5.0,
    },
];

pub(crate) const NAMES: [&str; 6] = ["Fajr", "Sunrise", "Dhuhr", "Asr", "Maghrib", "Isha"];

/// Minutes from local midnight for the six times.
pub(crate) fn times(date: NaiveDate, city: City, method: Method, hanafi_asr: bool) -> [f64; 6] {
    let n = date.ordinal() as f64;
    // Solar declination and equation of time (NOAA approximation).
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (n - 1.0);
    let eq_time = 229.18
        * (0.000075 + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();
    let lat = city.lat.to_radians();
    // Solar noon, minutes local.
    let noon = 720.0 - 4.0 * city.lon - eq_time + city.utc_offset * 60.0;
    let hour_angle = |alt_deg: f64| -> f64 {
        let alt = alt_deg.to_radians();
        let cos_h = (alt.sin() - lat.sin() * decl.sin()) / (lat.cos() * decl.cos());
        cos_h.clamp(-1.0, 1.0).acos().to_degrees() * 4.0 // minutes
    };
    let (fajr_angle, isha_angle) = method.angles();
    let sunrise = noon - hour_angle(-0.833);
    let maghrib = noon + hour_angle(-0.833);
    let fajr = noon - hour_angle(-fajr_angle);
    let isha = match isha_angle {
        Some(angle) => noon + hour_angle(-angle),
        None => maghrib + 90.0,
    };
    // Asr: shadow = factor x object + noon shadow.
    let factor = if hanafi_asr { 2.0 } else { 1.0 };
    let asr_alt = (1.0 / (factor + (lat - decl).tan().abs()))
        .atan()
        .to_degrees();
    let asr = noon + hour_angle(asr_alt);
    [fajr, sunrise, noon, asr, maghrib, isha]
}

pub(crate) fn hhmm(minutes: f64) -> String {
    let total = minutes.round() as i64;
    format!(
        "{:02}:{:02}",
        total.div_euclid(60) % 24,
        total.rem_euclid(60)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lusaka_times_are_ordered_and_plausible() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let t = times(date, CITIES[0], Method::Mwl, false);
        assert!(t.windows(2).all(|w| w[0] < w[1]), "{t:?}");
        assert!((240.0..330.0).contains(&t[0]), "fajr {}", hhmm(t[0]));
        assert!((1050.0..1170.0).contains(&t[4]), "maghrib {}", hhmm(t[4]));
    }
}
