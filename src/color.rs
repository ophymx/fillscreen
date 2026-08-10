//! Color math: black-body temperature to sRGB, and sRGB/linear conversion.

/// Approximate sRGB color of a black-body radiator at `kelvin`.
///
/// Tanner Helland's well-known curve fit. Accurate enough for a key light and
/// far cheaper than a real Planckian locus lookup.
pub fn kelvin_to_srgb(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1000.0, 40000.0) / 100.0;

    let r = if t <= 66.0 {
        255.0
    } else {
        329.698_73 * (t - 60.0).powf(-0.133_204_76)
    };

    let g = if t <= 66.0 {
        99.470_8 * t.ln() - 161.119_57
    } else {
        288.122_16 * (t - 60.0).powf(-0.075_514_85)
    };

    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_73 * (t - 10.0).ln() - 305.044_8
    };

    [
        (r / 255.0).clamp(0.0, 1.0),
        (g / 255.0).clamp(0.0, 1.0),
        (b / 255.0).clamp(0.0, 1.0),
    ]
}

/// Decode one sRGB-encoded channel to linear light.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Scale an sRGB triple by a 0..1 brightness.
///
/// The scaling happens in encoded space on purpose: users expect a dimmer slider
/// to feel linear, not photometric.
pub fn dim(srgb: [f32; 3], brightness: f32) -> [f32; 3] {
    let b = brightness.clamp(0.0, 1.0);
    [srgb[0] * b, srgb[1] * b, srgb[2] * b]
}

/// sRGB floats to the 0..255 bytes egui's color picker works in.
pub fn to_bytes(srgb: [f32; 3]) -> [u8; 3] {
    [
        (srgb[0] * 255.0).round().clamp(0.0, 255.0) as u8,
        (srgb[1] * 255.0).round().clamp(0.0, 255.0) as u8,
        (srgb[2] * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Inverse of [`to_bytes`].
pub fn from_bytes(rgb: [u8; 3]) -> [f32; 3] {
    [
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_light_is_red_heavy_and_cool_light_is_blue_heavy() {
        let warm = kelvin_to_srgb(2700.0);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "got {warm:?}");

        let cool = kelvin_to_srgb(9000.0);
        assert!(cool[2] > cool[1] && cool[1] > cool[0], "got {cool:?}");
    }

    #[test]
    fn daylight_is_near_neutral() {
        // 6500K is the sRGB white point, so all three channels should be close.
        let [r, g, b] = kelvin_to_srgb(6500.0);
        assert!(
            (r - g).abs() < 0.1 && (g - b).abs() < 0.15,
            "got {r},{g},{b}"
        );
    }

    #[test]
    fn every_temperature_stays_in_gamut() {
        for kelvin in (1000..=40000).step_by(250) {
            for channel in kelvin_to_srgb(kelvin as f32) {
                assert!(
                    (0.0..=1.0).contains(&channel) && channel.is_finite(),
                    "{kelvin}K produced {channel}"
                );
            }
        }
    }

    #[test]
    fn brightness_zero_is_black_and_one_is_unchanged() {
        let base = kelvin_to_srgb(5000.0);
        assert_eq!(dim(base, 0.0), [0.0, 0.0, 0.0]);
        assert_eq!(dim(base, 1.0), base);
    }

    #[test]
    fn srgb_linear_conversion_hits_the_known_anchors() {
        assert!((srgb_to_linear(0.0) - 0.0).abs() < 1e-6);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        // Mid-grey decodes to roughly 21.6% linear light.
        assert!((srgb_to_linear(0.5) - 0.2140).abs() < 1e-3);
    }

    #[test]
    fn byte_round_trip_is_lossless() {
        for value in 0..=255u8 {
            assert_eq!(to_bytes(from_bytes([value, value, value]))[0], value);
        }
    }
}
