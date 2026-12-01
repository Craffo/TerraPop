//! Daily grass-reference evapotranspiration from explicit weather observations.

use std::{error::Error, f64::consts::PI, fmt};

pub const MODEL_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherSite {
    /// North positive and south negative.
    pub latitude_deg: f64,
    pub elevation_m: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Humidity {
    VapourPressureKpa(f64),
    DewPointCelsius(f64),
    RelativeExtrema { min_percent: f64, max_percent: f64 },
    /// FAO-56's lower-information alternative to measured daily extremes.
    MeanRelativePercent(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SolarRadiation {
    /// Global radiation on a horizontal plane, in MJ/m² per day.
    MeasuredMjM2(f64),
    /// Estimate daily global radiation with the FAO defaults 0.25 and 0.50.
    SunshineHours(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DailyWeather {
    pub day_of_year: u16,
    pub min_air_c: f64,
    pub max_air_c: f64,
    pub humidity: Humidity,
    /// Mean wind speed over the day, in m/s at the sensor height.
    pub wind_m_s: f64,
    pub wind_height_m: f64,
    pub solar: SolarRadiation,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReferenceEvapotranspiration {
    pub reference_et_mm: f64,
    pub net_radiation_mj_m2: f64,
    pub extraterrestrial_radiation_mj_m2: f64,
    pub wind_at_two_metres_m_s: f64,
    pub wind_used_m_s: f64,
    pub vapour_pressure_deficit_kpa: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeatherError {
    SiteOrDate,
    Temperature,
    Humidity,
    Wind,
    Radiation,
    Unrepresentable,
}

impl fmt::Display for WeatherError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::SiteOrDate => "invalid site coordinates, elevation or day of year",
            Self::Temperature => "invalid daily air temperature extrema",
            Self::Humidity => "invalid or unrepresentable observed humidity",
            Self::Wind => "invalid daily wind speed or measurement height",
            Self::Radiation => "invalid solar data or unavailable clear-sky calculation",
            Self::Unrepresentable => "derived reference evapotranspiration is not finite",
        })
    }
}

impl Error for WeatherError {}

/// FAO-56 daily Penman–Monteith for the reference grass surface, with zero
/// daily soil heat flux. Negative vapour deficit contributes zero demand.
/// Negative net demand also returns zero, leaving condensation to the caller.
/// A 0.5 m/s floor applies to the equation under calm air. Measured radiation
/// above the daily extraterrestrial estimate is flagged for data review.
/// Crop coefficients and actual soil-water limitation are separate steps.
pub fn reference_et(site: WeatherSite, day: DailyWeather) -> Result<ReferenceEvapotranspiration, WeatherError> {
    let pressure_base = (293.0 - 0.0065 * site.elevation_m) / 293.0;
    if !(-90.0..=90.0).contains(&site.latitude_deg)
        || !site.elevation_m.is_finite() || !(1..=366).contains(&day.day_of_year)
        || pressure_base <= 0.0
    {
        return Err(WeatherError::SiteOrDate);
    }
    let pressure = 101.3 * pressure_base.powf(5.26);
    if !pressure.is_finite() {
        return Err(WeatherError::SiteOrDate);
    }
    if !valid_temperature(day.min_air_c) || !valid_temperature(day.max_air_c) || day.min_air_c > day.max_air_c {
        return Err(WeatherError::Temperature);
    }

    let mean_air_c = 0.5 * day.min_air_c + 0.5 * day.max_air_c;
    let saturation_min = saturation_kpa(day.min_air_c);
    let saturation_max = saturation_kpa(day.max_air_c);
    let saturation_mean = 0.5 * (saturation_min + saturation_max);
    let actual_vapour = actual_vapour_kpa(day.humidity, saturation_min, saturation_max)?;
    if actual_vapour > pressure {
        return Err(WeatherError::Humidity);
    }
    let vapour_pressure_deficit_kpa = (saturation_mean - actual_vapour).max(0.0);

    let wind_scale = (67.8 * day.wind_height_m - 5.42).ln();
    if !day.wind_height_m.is_finite() || !wind_scale.is_finite() || wind_scale <= 0.0
        || !day.wind_m_s.is_finite() || day.wind_m_s < 0.0
    {
        return Err(WeatherError::Wind);
    }
    let wind_at_two_metres_m_s = if day.wind_height_m == 2.0 { day.wind_m_s } else { day.wind_m_s * (4.87 / wind_scale) };
    let wind_used_m_s = wind_at_two_metres_m_s.max(0.5);

    let (extraterrestrial_radiation_mj_m2, daylight_hours) = sun_geometry(site.latitude_deg, day.day_of_year);
    let clear_sky = (0.75 + 2e-5 * site.elevation_m) * extraterrestrial_radiation_mj_m2;
    let solar = match day.solar {
        SolarRadiation::MeasuredMjM2(value) if value.is_finite() && value >= 0.0 => value,
        SolarRadiation::SunshineHours(hours) if daylight_hours > 0.0 && (0.0..=daylight_hours).contains(&hours) => {
            (0.25 + 0.5 * hours / daylight_hours) * extraterrestrial_radiation_mj_m2
        }
        _ => return Err(WeatherError::Radiation),
    };
    if clear_sky <= 0.0 || solar > extraterrestrial_radiation_mj_m2 {
        return Err(WeatherError::Radiation);
    }
    let cloudiness = 1.35 * (solar / clear_sky).min(1.0) - 0.35;
    let outgoing_planck = 4.903e-9 * ((day.min_air_c + 273.16).powi(4) + (day.max_air_c + 273.16).powi(4)) * 0.5;
    let outgoing_longwave = outgoing_planck * (0.34 - 0.14 * actual_vapour.sqrt()) * cloudiness;
    let net_radiation_mj_m2 = 0.77 * solar - outgoing_longwave;

    let slope = 4098.0 * saturation_kpa(mean_air_c) / (mean_air_c + 237.3).powi(2);
    let psychrometric = 0.000665 * pressure;
    let radiation_term = 0.408 * slope * net_radiation_mj_m2;
    let aerodynamic_term = psychrometric * (900.0 / (mean_air_c + 273.0))
        * wind_used_m_s * vapour_pressure_deficit_kpa;
    let demand = (radiation_term + aerodynamic_term) / (slope + psychrometric * (1.0 + 0.34 * wind_used_m_s));
    if !demand.is_finite() {
        return Err(WeatherError::Unrepresentable);
    }
    Ok(ReferenceEvapotranspiration {
        reference_et_mm: if demand > 0.0 { demand } else { 0.0 },
        net_radiation_mj_m2, extraterrestrial_radiation_mj_m2,
        wind_at_two_metres_m_s, wind_used_m_s, vapour_pressure_deficit_kpa,
    })
}

fn sun_geometry(latitude_deg: f64, day_of_year: u16) -> (f64, f64) {
    let latitude = latitude_deg.to_radians();
    let phase = (2.0 * PI / 365.0) * f64::from(day_of_year);
    let inverse_distance = 1.0 + 0.033 * phase.cos();
    let declination = 0.409 * (phase - 1.39).sin();
    let sunset = (-latitude.tan() * declination.tan()).clamp(-1.0, 1.0).acos();
    let radiation = (1440.0 / PI) * 0.0820 * inverse_distance
        * (sunset * latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * sunset.sin());
    (radiation.max(0.0), (24.0 / PI) * sunset)
}

fn actual_vapour_kpa(humidity: Humidity, saturation_min: f64, saturation_max: f64) -> Result<f64, WeatherError> {
    let percent = |value: f64| (0.0..=100.0).contains(&value);
    match humidity {
        Humidity::VapourPressureKpa(kpa) if kpa.is_finite() && kpa >= 0.0 => Ok(kpa),
        Humidity::DewPointCelsius(celsius) if valid_temperature(celsius) => Ok(saturation_kpa(celsius)),
        Humidity::RelativeExtrema { min_percent, max_percent }
            if percent(min_percent) && percent(max_percent) && min_percent <= max_percent =>
        {
            Ok((saturation_min * max_percent + saturation_max * min_percent) / 200.0)
        }
        Humidity::MeanRelativePercent(mean) if percent(mean) => Ok((saturation_min + saturation_max) * mean / 200.0),
        _ => Err(WeatherError::Humidity),
    }
}

fn valid_temperature(celsius: f64) -> bool {
    celsius.is_finite() && celsius > -237.3
}

fn saturation_kpa(celsius: f64) -> f64 {
    0.6108 * (17.27 * (celsius / (celsius + 237.3))).exp()
}
